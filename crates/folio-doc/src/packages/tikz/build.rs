//! The builder side of TikZ (SPEC §5.11): reads the statements of a picture from the
//! AST into a [`Picture`]: tokens, statements, styles, `\foreach`, keys, beamer
//! overlays. Entry points: `Builder::tikz_picture` (the environment), `tikz_inline`
//! (`\tikz` and `\tikzstyle`, called from `Builder::list`), `tikz_command`.
//!
//! A picture body is TikZ code that the parser read as text (`@foreign`): runs of
//! characters, groups, formulas and commands. It is flattened into [`Tok`]s (groups and
//! formulas stay whole) and read statement by statement. Styles (`\tikzset`,
//! `name/.style`) are token lists expanded where a key names them; `\foreach` bodies
//! are read once per iteration with the loop variables substituted, as pgffor does.

use super::math::{self, NoEnv};
use super::{CalcTerm, Coord, CoordKind, El, Opt, PNode, Path, Picture, Place, Rel, Shape, Stmt};
use super::{Tip, TipKind, UnitVec};
use crate::build::Builder;
use crate::packages::Call;
use crate::tree::Node;
use folio_layout::{LineCap, LineJoin};
use folio_syntax::ast::{ArgShape, ArgValue, Environment, NodeKind};
use folio_syntax::NodeId;
use std::collections::HashMap;

/// One token of TikZ code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tok {
    /// A character.
    Ch(char),
    /// A command (AST node).
    Cs(NodeId),
    /// A `{..}` group (AST node).
    Group(NodeId),
    /// A formula (AST node).
    Math(NodeId),
    /// Anything else (an environment).
    Other(NodeId),
}

/// The module's state (`b.pkg.tikz`).
#[derive(Debug, Default)]
pub(crate) struct TikzState {
    /// Styles by name: their key lists.
    styles: HashMap<String, Vec<Tok>>,
    /// `/.default` values of styles with an argument.
    defaults: HashMap<String, String>,
    /// Loop variables and `\pgfmathsetmacro` results, innermost last.
    vars: Vec<(String, String)>,
    /// Style expansion depth (a style that names itself stops).
    depth: u32,
    /// beamer: the statements read now are covered (`\uncover`, `\pause`).
    hidden: bool,
    /// The picture or command being read (for diagnostics).
    span: Option<folio_diag::Span>,
    /// `domain`, `samples` and `variable` of `plot`.
    plot: Option<Box<(String, String, String)>>,
}

/// The upper bound of `\foreach` iterations in one picture (a runaway loop stops).
const MAX_ITERATIONS: usize = 10_000;

/// A reader over tokens.
struct Rd {
    t: Vec<Tok>,
    i: usize,
}

impl Rd {
    fn new(t: Vec<Tok>) -> Rd {
        Rd { t, i: 0 }
    }
    fn ws(&mut self) {
        while matches!(self.t.get(self.i), Some(Tok::Ch(c)) if c.is_whitespace()) {
            self.i += 1;
        }
    }
    fn peek(&mut self) -> Option<Tok> {
        self.ws();
        self.t.get(self.i).copied()
    }
    fn ch(&mut self) -> Option<char> {
        match self.peek()? {
            Tok::Ch(c) => Some(c),
            _ => None,
        }
    }
    fn ch_at(&self, k: usize) -> Option<char> {
        match self.t.get(self.i + k)? {
            Tok::Ch(c) => Some(*c),
            _ => None,
        }
    }
    fn next(&mut self) -> Option<Tok> {
        let t = self.t.get(self.i).copied();
        self.i += 1;
        t
    }
    fn eat(&mut self, c: char) -> bool {
        if self.ch() == Some(c) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn eat2(&mut self, a: char, b: char) -> bool {
        if self.ch() == Some(a) && self.ch_at(1) == Some(b) {
            self.i += 2;
            true
        } else {
            false
        }
    }
    /// A word of letters (and spaces between words of a multi-word keyword are not
    /// read: one word).
    fn word(&mut self) -> String {
        self.ws();
        let mut w = String::new();
        while let Some(c) = self.ch_at(0).filter(char::is_ascii_alphabetic) {
            w.push(c);
            self.i += 1;
        }
        w
    }
    fn peek_word(&mut self) -> String {
        let save = self.i;
        let w = self.word();
        self.i = save;
        w
    }
    /// After the opening `open`: the tokens up to the balancing `close`.
    fn balanced(&mut self, open: char, close: char) -> Vec<Tok> {
        let mut depth = 0usize;
        let mut out = Vec::new();
        while let Some(t) = self.next() {
            match t {
                Tok::Ch(c) if c == close && depth == 0 => return out,
                Tok::Ch(c) if c == close => depth -= 1,
                Tok::Ch(c) if c == open => depth += 1,
                _ => {}
            }
            out.push(t);
        }
        out
    }
    /// `[..]` if one follows.
    fn bracket(&mut self) -> Option<Vec<Tok>> {
        self.eat('[').then(|| self.balanced('[', ']'))
    }
    /// The tokens up to the next `;` (consumed) at bracket depth 0.
    fn statement(&mut self) -> Vec<Tok> {
        let mut out = Vec::new();
        let mut depth = 0i32;
        while let Some(t) = self.next() {
            match t {
                Tok::Ch(';') if depth <= 0 => return out,
                Tok::Ch('[' | '(') => depth += 1,
                Tok::Ch(']' | ')') => depth -= 1,
                _ => {}
            }
            out.push(t);
        }
        out
    }
    fn done(&mut self) -> bool {
        self.peek().is_none()
    }
}

/// Splits `toks` at `sep` outside brackets and parentheses.
fn split(toks: &[Tok], sep: char) -> Vec<&[Tok]> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    for (k, t) in toks.iter().enumerate() {
        match t {
            Tok::Ch('[' | '(') => depth += 1,
            Tok::Ch(']' | ')') => depth -= 1,
            Tok::Ch(c) if *c == sep && depth == 0 => {
                out.push(&toks[start..k]);
                start = k + 1;
            }
            _ => {}
        }
    }
    out.push(&toks[start..]);
    out
}

/// A number as pgf prints a loop value (`3`, `0.5`).
fn fmt_num(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 {
        format!("{}", v.round() as i64)
    } else {
        let s = format!("{v:.5}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// The direction of a position keyword (`above left` → (-1, 1)).
pub(crate) fn direction(w: &str) -> Option<(i8, i8)> {
    Some(match w {
        "above" | "north" => (0, 1),
        "below" | "south" => (0, -1),
        "left" | "west" => (-1, 0),
        "right" | "east" => (1, 0),
        "above left" | "north west" => (-1, 1),
        "above right" | "north east" => (1, 1),
        "below left" | "south west" => (-1, -1),
        "below right" | "south east" => (1, -1),
        _ => return None,
    })
}

/// An arrow tip name, with `arrows.meta` options (`Stealth[length=3mm]`).
fn tip(name: &str) -> Option<Tip> {
    let n = name.trim().trim_start_matches('{').trim_end_matches('}');
    let (base, args) = n.split_once('[').unwrap_or((n, ""));
    let base = base.trim();
    let kind = match base {
        "" => TipKind::None,
        ">" | "<" | ">>" | "<<" => TipKind::Default,
        "to"
        | "To"
        | "to reversed"
        | "angle 45"
        | "angle 60"
        | "angle 90"
        | "Straight Barb"
        | "Rightarrow"
        | "Classical TikZ Rightarrow"
        | "Computer Modern Rightarrow"
        | "Bracket" => TipKind::To,
        "latex" | "Latex" | "latex'" | "latex reversed" => TipKind::Latex,
        "stealth" | "Stealth" | "stealth'" | "Triangle" | "triangle 45" | "triangle 60"
        | "triangle 90" | "open triangle 45" | "open triangle 60" | "Kite" | "Arc Barb" => {
            TipKind::Stealth
        }
        "|" | "Bar" | "bar" => TipKind::Bar,
        "*" | "Circle" | "Square" => TipKind::Disc,
        "o" => TipKind::Circle,
        _ => return None,
    };
    let mut t = Tip::new(kind);
    t.meta = base.starts_with(|c: char| c.is_ascii_uppercase());
    for (k, v) in crate::keyval::pairs(args.trim_end_matches(']')) {
        let v = math::number(&v, &NoEnv);
        match k.as_str() {
            "length" => t.length = v,
            "width" => t.width = v,
            _ => {}
        }
    }
    Some(t)
}

/// `->`, `<->`, `latex-latex`, `-{Stealth[length=3mm]}`: (start, end) tips.
fn arrows(spec: &str) -> Option<(Tip, Tip)> {
    let s = spec.trim();
    let mut depth = 0i32;
    // the separating `-`: the first at depth 0 that has a tip on each side
    for (k, c) in s.char_indices() {
        match c {
            '{' | '[' => depth += 1,
            '}' | ']' => depth -= 1,
            '-' if depth == 0 => {
                if let (Some(a), Some(b)) = (tip(&s[..k]), tip(&s[k + 1..])) {
                    return Some((a, b));
                }
            }
            _ => {}
        }
    }
    None
}

/// The parameter `#1` of a style replaced by `arg`.
fn subst_param(toks: &[Tok], arg: &[Tok]) -> Vec<Tok> {
    let mut out = Vec::with_capacity(toks.len());
    let mut k = 0;
    while k < toks.len() {
        if toks[k] == Tok::Ch('#') && toks.get(k + 1) == Some(&Tok::Ch('1')) {
            out.extend_from_slice(arg);
            k += 2;
            continue;
        }
        out.push(toks[k]);
        k += 1;
    }
    out
}

impl Builder<'_> {
    // ------------------------------------------------------------ tokens

    /// A loop variable's or macro's value.
    fn tikz_var(&self, name: &str) -> Option<&str> {
        self.pkg
            .tikz
            .vars
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// The tokens of AST nodes (loop variables substituted).
    fn tikz_toks(&self, ids: &[NodeId], out: &mut Vec<Tok>) {
        for &id in ids {
            match self.ast.kind(id) {
                NodeKind::Text(t) => out.extend(self.s(*t).chars().map(Tok::Ch)),
                NodeKind::Space | NodeKind::ParBreak => out.push(Tok::Ch(' ')),
                NodeKind::Tilde => out.push(Tok::Ch('~')),
                NodeKind::Comment(_) => {}
                NodeKind::Group(_) => out.push(Tok::Group(id)),
                NodeKind::Math(_) => out.push(Tok::Math(id)),
                NodeKind::AlignMark => out.push(Tok::Ch('&')),
                NodeKind::Assignment(a) => {
                    out.push(Tok::Ch('\\'));
                    out.extend(
                        self.s(a.target)
                            .trim_start_matches('\\')
                            .chars()
                            .map(Tok::Ch),
                    );
                    self.tikz_toks(&a.value, out);
                }
                NodeKind::Param { number, .. } => {
                    out.push(Tok::Ch('#'));
                    out.push(Tok::Ch(char::from(b'0' + number)));
                }
                NodeKind::Command(c) => {
                    let name = self.s(c.name);
                    // `\the<counter>` of a LaTeX counter: its value (a counter set in
                    // the picture, `\pgfmathsetcounter`, is read again at each use)
                    let counter = name
                        .strip_prefix("the")
                        .filter(|n| !n.is_empty() && self.counters.exists(n));
                    if let Some(v) = self.tikz_var(name) {
                        out.extend(v.chars().map(Tok::Ch));
                        // arguments the parser gave the name (`\r` is an accent)
                        for a in &c.args {
                            if let ArgValue::Nodes(n) = &a.value {
                                self.tikz_toks(n, out);
                            }
                        }
                    } else if let Some(n) = counter {
                        out.extend(self.counters.the(n).chars().map(Tok::Ch));
                    } else {
                        out.push(Tok::Cs(id));
                    }
                }
                _ => out.push(Tok::Other(id)),
            }
        }
    }

    /// The tokens of a group's content.
    fn tikz_group_toks(&self, id: NodeId) -> Vec<Tok> {
        let mut out = Vec::new();
        if let NodeKind::Group(c) = self.ast.kind(id) {
            self.tikz_toks(c, &mut out);
        }
        out
    }

    /// Re-substitutes loop variables in already read tokens.
    fn tikz_subst(&self, toks: &[Tok]) -> Vec<Tok> {
        let mut out = Vec::with_capacity(toks.len());
        for &t in toks {
            match t {
                Tok::Cs(id) => self.tikz_toks(&[id], &mut out),
                _ => out.push(t),
            }
        }
        out
    }

    /// The text of tokens (groups with their braces, formulas with their `$`).
    fn tikz_text(&self, toks: &[Tok]) -> String {
        let mut s = String::new();
        for &t in toks {
            match t {
                Tok::Ch(c) => s.push(c),
                Tok::Cs(id) => match self.ast.kind(id) {
                    NodeKind::Command(c) if c.args.is_empty() => {
                        s.push('\\');
                        s.push_str(self.s(c.name));
                    }
                    _ => s.push_str(&self.src(&[id])),
                },
                Tok::Group(id) => {
                    s.push('{');
                    s.push_str(&self.tikz_text(&self.tikz_group_toks(id)));
                    s.push('}');
                }
                Tok::Math(id) | Tok::Other(id) => s.push_str(&self.src(&[id])),
            }
        }
        s
    }

    /// The text of tokens without one pair of enclosing braces, trimmed.
    fn tikz_value(&self, toks: &[Tok]) -> String {
        let t = trim_toks(toks);
        if let [Tok::Group(id)] = t {
            return self
                .tikz_text(&self.tikz_group_toks(*id))
                .trim()
                .to_string();
        }
        self.tikz_text(t).trim().to_string()
    }

    // ------------------------------------------------------------ commands

    /// `\tikzset`, `\tikzstyle`, `\usetikzlibrary`, `\pgfmathsetmacro`, ... outside a
    /// picture's statements.
    pub(crate) fn tikz_command(&mut self, c: &Call<'_>) {
        self.pkg.tikz.span = Some(c.span);
        match c.name {
            "tikzset" | "pgfkeys" => {
                let Some(ArgValue::Nodes(n)) = c.cmd.args.first().map(|a| &a.value) else {
                    return;
                };
                let mut t = Vec::new();
                self.tikz_toks(n, &mut t);
                let mut sink = Vec::new();
                self.tikz_opts(&t, &mut sink);
            }
            "pgfmathsetmacro" | "pgfmathtruncatemacro" | "pgfmathsetlengthmacro" => {
                self.tikz_setmacro(c.name, &c.cmd.args);
            }
            // \tikzstyle is read with the text after it (`tikz_inline`)
            _ => {}
        }
    }

    /// `\setcounter`, `\addtocounter`, `\stepcounter` and pgfmath's
    /// `\pgfmathsetcounter`/`\pgfmathaddtocounter` among a picture's statements: the
    /// value is a pgfmath expression (with loop variables and `\the<counter>`), the
    /// counter is the document's (SPEC §5.11).
    fn tikz_counter(&mut self, cmd: &str, args: &[folio_syntax::ast::Arg]) {
        let name = self.arg_text(args.first()).unwrap_or_default();
        let name = name.trim().to_string();
        if name.is_empty() || !self.counters.exists(&name) {
            return;
        }
        if cmd == "stepcounter" {
            self.counters.step(&name);
            return;
        }
        let mut t = Vec::new();
        if let Some(ArgValue::Nodes(n)) = args.get(1).map(|a| &a.value) {
            self.tikz_toks(n, &mut t);
        }
        let expr = self.tikz_text(&t);
        let Some(v) = math::eval(&expr, &NoEnv) else {
            return;
        };
        #[allow(clippy::cast_possible_truncation)]
        let v = v.v.trunc() as i64;
        if cmd.contains("add") {
            self.counters.add(&name, v);
        } else {
            self.counters.set(&name, v);
        }
    }

    fn tikz_setmacro(&mut self, cmd: &str, args: &[folio_syntax::ast::Arg]) {
        let name = self
            .arg_src(args.first())
            .unwrap_or_default()
            .trim_start_matches('\\')
            .to_string();
        let mut t = Vec::new();
        if let Some(ArgValue::Nodes(n)) = args.get(1).map(|a| &a.value) {
            self.tikz_toks(n, &mut t);
        }
        let expr = self.tikz_text(&t);
        let v = match math::eval(&expr, &NoEnv) {
            Some(v) if cmd == "pgfmathtruncatemacro" => fmt_num(v.v.trunc()),
            Some(v) if v.dim || cmd == "pgfmathsetlengthmacro" => format!("{}pt", fmt_num(v.v)),
            Some(v) => fmt_num(v.v),
            // registers: evaluated where the value is used
            None => format!("({expr})"),
        };
        if name.is_empty() {
            return;
        }
        // a macro set again (a loop body, a table cell) replaces its value
        match self
            .pkg
            .tikz
            .vars
            .iter_mut()
            .rev()
            .find(|(n, _)| *n == name)
        {
            Some(slot) => slot.1 = v,
            None => self.pkg.tikz.vars.push((name, v)),
        }
    }

    /// Material after `\tikz` or `\tikzstyle` in a list (`ids[i]`): reads the inline
    /// picture or the style and returns the index of the next node to build. The text
    /// after a statement's `;` in the same text node is built as text.
    pub(crate) fn tikz_inline(&mut self, ids: &[NodeId], i: usize, out: &mut Vec<Node>) -> usize {
        let style = self.ast.command_name(ids[i]) == Some("tikzstyle");
        self.pkg.tikz.span = Some(self.ast.span(ids[i]));
        let mut toks = Vec::new();
        let mut j = i + 1;
        let mut rest: Option<String> = None;
        // the tokens up to the end of the picture or style
        'nodes: while j < ids.len() {
            let id = ids[j];
            j += 1;
            if let NodeKind::Text(t) = self.ast.kind(id) {
                let text = self.s(*t);
                for (k, c) in text.char_indices() {
                    toks.push(Tok::Ch(c));
                    if done_inline(&toks, style) {
                        let r = &text[k + c.len_utf8()..];
                        if !r.is_empty() {
                            rest = Some(r.to_string());
                        }
                        break 'nodes;
                    }
                }
                continue;
            }
            self.tikz_toks(&[id], &mut toks);
            if done_inline(&toks, style) {
                break;
            }
        }
        if style {
            // `\tikzstyle{name}=[keys]`
            let name = match self.ast.kind(ids[i]) {
                NodeKind::Command(c) => self.arg_text(c.args.first()).unwrap_or_default(),
                _ => String::new(),
            };
            let mut r = Rd::new(toks);
            let append = r.eat('+');
            r.eat('=');
            let keys = r.bracket().unwrap_or_default();
            self.tikz_define(&name, &keys, append);
        } else {
            let mut r = Rd::new(toks);
            let opts = r.bracket().unwrap_or_default();
            let body = match r.peek() {
                Some(Tok::Group(g)) => self.tikz_group_toks(g),
                _ => r.t[r.i..].to_vec(),
            };
            let pic = self.tikz_read(&opts, body);
            out.push(Node::Tikz(Box::new(pic)));
        }
        if let Some(r) = rest {
            self.push_text(out, &r);
        }
        j
    }

    // ------------------------------------------------------------ pictures

    /// A `tikzpicture` environment.
    pub(crate) fn tikz_picture(&mut self, e: &Environment, out: &mut Vec<Node>) {
        self.pkg.tikz.span = Some(e.begin_span);
        let mut opts = Vec::new();
        if let Some(ArgValue::Nodes(n)) = e.args.first().map(|a| &a.value) {
            self.tikz_toks(n, &mut opts);
        }
        let mut body = Vec::new();
        self.tikz_toks(&e.body, &mut body);
        let pic = self.tikz_read(&opts, body);
        out.push(Node::Tikz(Box::new(pic)));
    }

    /// Reads a picture: its options, then its statements, with the styles it defines
    /// local to it.
    fn tikz_read(&mut self, opts: &[Tok], body: Vec<Tok>) -> Picture {
        let saved = self.tikz_save();
        let mut o = Vec::new();
        if let Some(every) = self.pkg.tikz.styles.get("every picture").cloned() {
            self.tikz_opts(&every, &mut o);
        }
        self.tikz_opts(opts, &mut o);
        let mut stmts = Vec::new();
        self.tikz_stmts(body, &mut stmts, &mut 0);
        self.tikz_restore(saved);
        Picture {
            opts: o,
            body: stmts,
        }
    }

    fn tikz_save(&self) -> (HashMap<String, Vec<Tok>>, usize, bool) {
        let t = &self.pkg.tikz;
        (t.styles.clone(), t.vars.len(), t.hidden)
    }

    fn tikz_restore(&mut self, s: (HashMap<String, Vec<Tok>>, usize, bool)) {
        let t = &mut self.pkg.tikz;
        t.styles = s.0;
        t.vars.truncate(s.1);
        t.hidden = s.2;
    }

    /// Reads statements.
    #[allow(clippy::too_many_lines)]
    fn tikz_stmts(&mut self, toks: Vec<Tok>, out: &mut Vec<Stmt>, iters: &mut usize) {
        let mut r = Rd::new(toks);
        while let Some(t) = r.peek() {
            match t {
                Tok::Ch(_) => {
                    r.i += 1;
                }
                Tok::Group(g) => {
                    r.i += 1;
                    let saved = self.tikz_save();
                    let mut inner = Vec::new();
                    let gt = self.tikz_group_toks(g);
                    self.tikz_stmts(gt, &mut inner, iters);
                    self.tikz_restore(saved);
                    out.push(Stmt::Scope(Vec::new(), inner));
                }
                Tok::Math(_) => {
                    r.i += 1;
                }
                Tok::Other(id) => {
                    r.i += 1;
                    if matches!(self.ast.kind(id), NodeKind::Environment(_)) {
                        self.tikz_env(id, out, iters);
                    } else {
                        self.tikz_other(id, None);
                    }
                }
                Tok::Cs(id) => {
                    r.i += 1;
                    let NodeKind::Command(c) = self.ast.kind(id) else {
                        continue;
                    };
                    let name = self.s(c.name).to_string();
                    match name.as_str() {
                        "draw" | "fill" | "filldraw" | "path" | "node" | "coordinate" | "clip"
                        | "shade" | "shadedraw" | "pattern" | "useasboundingbox" => {
                            // beamer: `\draw<2->` is `\only<2->{\draw}`
                            let shown = self.tikz_spec(&mut r);
                            let st = r.statement();
                            if shown {
                                let p = self.tikz_path(&name, st);
                                out.push(Stmt::Path(Box::new(p)));
                            }
                        }
                        "foreach" => self.tikz_foreach(&mut r, out, iters),
                        "tikzset" | "pgfkeys" => {
                            if let Some(ArgValue::Nodes(n)) = c.args.first().map(|a| &a.value) {
                                let mut t = Vec::new();
                                self.tikz_toks(n, &mut t);
                                let mut sink = Vec::new();
                                self.tikz_opts(&t, &mut sink);
                            }
                        }
                        "tikzstyle" => {
                            let n = self.arg_text(c.args.first()).unwrap_or_default();
                            let append = r.eat('+');
                            r.eat('=');
                            let keys = r.bracket().unwrap_or_default();
                            self.tikz_define(&n, &keys, append);
                        }
                        "pgfmathsetmacro" | "pgfmathtruncatemacro" | "pgfmathsetlengthmacro" => {
                            let args = c.args.clone();
                            self.tikz_setmacro(&name, &args);
                        }
                        "setcounter"
                        | "addtocounter"
                        | "pgfmathsetcounter"
                        | "pgfmathaddtocounter"
                        | "stepcounter" => {
                            let args = c.args.clone();
                            self.tikz_counter(&name, &args);
                        }
                        "pause" => {
                            if let Some(on) = self.beamer_tikz_pause() {
                                if !on {
                                    self.pkg.tikz.hidden = true;
                                }
                            }
                        }
                        "only" | "uncover" | "visible" | "invisible" | "onslide" | "alt"
                        | "temporal" => self.tikz_overlay(&name, id, &mut r, out, iters),
                        _ => self.tikz_other(id, Some(&name)),
                    }
                }
            }
        }
    }

    /// A command or definition among a picture's statements: built for its effect
    /// (`\definecolor`, `\setlength`, `\newcommand`); what it would typeset is not
    /// drawn (warned once per command).
    fn tikz_other(&mut self, id: NodeId, name: Option<&str>) {
        let mut sink = Vec::new();
        self.node(id, &mut sink);
        let visible = sink.iter().any(|n| {
            !matches!(
                n,
                Node::Color(_)
                    | Node::Font(_)
                    | Node::Par(_)
                    | Node::SetLength { .. }
                    | Node::Space
            )
        });
        if let (true, Some(name)) = (visible, name) {
            let span = self.ast.span(id);
            self.warn_once(
                &format!("tikz:\\{name}"),
                span,
                format!(
                    "`\\{name}` in a TikZ picture is not supported (SPEC §5.11); it is ignored"
                ),
            );
        }
    }

    /// An environment inside a picture: `scope` (options), `pgfonlayer` and others
    /// (their bodies).
    fn tikz_env(&mut self, id: NodeId, out: &mut Vec<Stmt>, iters: &mut usize) {
        let NodeKind::Environment(e) = self.ast.kind(id) else {
            return;
        };
        let name = self.s(e.name).to_string();
        if matches!(
            name.as_str(),
            "axis"
                | "semilogxaxis"
                | "semilogyaxis"
                | "loglogaxis"
                | "polaraxis"
                | "groupplot"
                | "ternaryaxis"
                | "smithchart"
        ) {
            self.tikz_axis(e, out);
            return;
        }
        let saved = self.tikz_save();
        let mut opts = Vec::new();
        if name == "scope" {
            if let Some(ArgValue::Nodes(n)) = e.args.first().map(|a| &a.value) {
                let mut t = Vec::new();
                self.tikz_toks(n, &mut t);
                self.tikz_opts(&t, &mut opts);
            }
        } else if name == "pgfonlayer" {
            if self
                .arg_text(e.args.first())
                .is_some_and(|l| l.contains("back"))
            {
                opts.push(Opt::Background);
            }
        } else {
            let span = self.ast.span(id);
            self.warn_once(
                &format!("tikz:{{{name}}}"),
                span,
                format!("`{name}` in a TikZ picture is not supported (SPEC §5.11); its statements are read"),
            );
        }
        let mut body = Vec::new();
        self.tikz_toks(&e.body, &mut body);
        let mut inner = Vec::new();
        self.tikz_stmts(body, &mut inner, iters);
        self.tikz_restore(saved);
        out.push(Stmt::Scope(opts, inner));
    }

    /// A pgfplots axis: not drawn; an empty box of its `width` and `height` (pgfplots'
    /// defaults, 240pt by 207pt) keeps the room it takes.
    fn tikz_axis(&mut self, e: &Environment, out: &mut Vec<Stmt>) {
        let span = e.begin_span;
        // beamer: its overlay specifications still count slides
        self.beamer_scan_math(&e.body);
        self.warn_once(
            "tikz:axis",
            span,
            "pgfplots axes are not supported (SPEC §5.11); the room is left empty".into(),
        );
        let mut size = ("240pt".to_string(), "207pt".to_string());
        if let Some(ArgValue::Nodes(n)) = e.args.first().map(|a| &a.value) {
            let mut t = Vec::new();
            self.tikz_toks(n, &mut t);
            for item in split(&t, ',') {
                let text = self.tikz_text(item);
                if let Some((k, v)) = text.split_once('=') {
                    match k.trim() {
                        "width" => size.0 = v.trim().to_string(),
                        "height" => size.1 = v.trim().to_string(),
                        _ => {}
                    }
                }
            }
        }
        let origin = Coord {
            rel: Rel::Abs,
            kind: CoordKind::Xy("0pt".into(), "0pt".into()),
        };
        let corner = Coord {
            rel: Rel::Abs,
            kind: CoordKind::Xy(size.0, size.1),
        };
        out.push(Stmt::Path(Box::new(Path {
            opts: Vec::new(),
            items: vec![El::Move(origin), El::Rect(corner)],
            hidden: true,
        })));
    }

    /// A beamer overlay specification `<..>` after a path command: `false` if the
    /// statement is not on this slide.
    fn tikz_spec(&mut self, r: &mut Rd) -> bool {
        if r.ch() != Some('<') {
            return true;
        }
        r.i += 1;
        let spec = r.balanced('<', '>');
        let s = self.tikz_text(&spec);
        self.beamer_tikz_spec(&s).unwrap_or(true)
    }

    /// `\only`, `\uncover`, `\visible`, `\invisible`, `\onslide`, `\alt`, `\temporal`
    /// around statements (SPEC §5.10.2): the statements are read, skipped or covered.
    fn tikz_overlay(
        &mut self,
        name: &str,
        id: NodeId,
        r: &mut Rd,
        out: &mut Vec<Stmt>,
        iters: &mut usize,
    ) {
        let NodeKind::Command(c) = self.ast.kind(id) else {
            return;
        };
        // the specification and the braced arguments, as the beamer signatures give them
        let mut spec = None;
        let mut bodies: Vec<Vec<NodeId>> = Vec::new();
        for a in &c.args {
            match (&a.shape, &a.value) {
                (ArgShape::Delimited('<', _), ArgValue::Nodes(n)) => {
                    spec = Some(self.src(n));
                }
                (ArgShape::Brace, ArgValue::Nodes(n)) => bodies.push(n.clone()),
                _ => {}
            }
        }
        if spec.is_none() && r.ch() == Some('<') {
            spec = Some(self.tikz_text(&{
                r.i += 1;
                r.balanced('<', '>')
            }));
        }
        let on = spec
            .as_deref()
            .and_then(|s| self.beamer_tikz_spec(s))
            .unwrap_or(true);
        if bodies.is_empty() && matches!(name, "onslide" | "uncover" | "visible" | "only") {
            // `\onslide<2->` without braces covers what follows; braces may come as a
            // separate group
            if let Some(Tok::Group(g)) = r.peek() {
                r.i += 1;
                if let NodeKind::Group(ch) = self.ast.kind(g) {
                    bodies.push(ch.clone());
                }
            } else {
                if !on {
                    self.pkg.tikz.hidden = true;
                } else if name == "onslide" {
                    self.pkg.tikz.hidden = false;
                }
                return;
            }
        }
        let pick: Option<(usize, bool)> = match name {
            "only" => on.then_some((0, false)),
            "uncover" | "visible" | "onslide" => Some((0, !on)),
            "invisible" => Some((0, on)),
            "alt" => Some((usize::from(!on), false)),
            "temporal" => Some((usize::from(!on), false)),
            _ => None,
        };
        // the material not read on this slide still counts slides
        for (i, b) in bodies.iter().enumerate() {
            if pick.is_none_or(|(k, _)| k != i) {
                self.beamer_scan_math(b);
            }
        }
        let Some((k, hide)) = pick else { return };
        let Some(body) = bodies.get(k) else { return };
        let mut t = Vec::new();
        self.tikz_toks(body, &mut t);
        let was = self.pkg.tikz.hidden;
        self.pkg.tikz.hidden = was || hide;
        self.tikz_stmts(t, out, iters);
        self.pkg.tikz.hidden = was;
    }

    /// `\foreach \x [count=\i] in {list} body`
    fn tikz_foreach(&mut self, r: &mut Rd, out: &mut Vec<Stmt>, iters: &mut usize) {
        // variables: `\x` or `\x/\y`
        let mut vars = Vec::new();
        while let Some(Tok::Cs(id)) = r.peek() {
            r.i += 1;
            if let Some(n) = self.ast.command_name(id) {
                vars.push(n.to_string());
            }
            if !r.eat('/') {
                break;
            }
        }
        let mut count: Option<(String, i64)> = None;
        let mut evaluate: Vec<(String, String, String)> = Vec::new();
        if let Some(opts) = r.bracket() {
            for item in split(&opts, ',') {
                let text = self.tikz_text(item);
                let t = text.trim();
                if let Some(c) = t.strip_prefix("count") {
                    let c = c.trim_start().trim_start_matches('=').trim();
                    let (v, from) = match c.split_once("from") {
                        Some((v, f)) => (v.trim(), f.trim().parse().unwrap_or(1)),
                        None => (c, 1),
                    };
                    count = Some((v.trim_start_matches('\\').to_string(), from));
                } else if let Some(e) = t.strip_prefix("evaluate") {
                    // evaluate=\x as \y using expr
                    let e = e.trim_start().trim_start_matches('=').trim();
                    if let Some((src, rest)) = e.split_once(" as ") {
                        let (dst, using) = rest.split_once("using").unwrap_or((rest, ""));
                        evaluate.push((
                            src.trim().trim_start_matches('\\').to_string(),
                            dst.trim().trim_start_matches('\\').to_string(),
                            using.trim().to_string(),
                        ));
                    }
                }
            }
        }
        if r.word() != "in" {
            return;
        }
        let list = match r.peek() {
            Some(Tok::Group(g)) => {
                r.i += 1;
                self.tikz_text(&self.tikz_group_toks(g))
            }
            Some(t) => {
                r.i += 1;
                self.tikz_text(&[t])
            }
            None => return,
        };
        let items = foreach_items(&list);
        // the body: a group or one statement
        let body: Vec<Tok> = match r.peek() {
            Some(Tok::Group(g)) => {
                r.i += 1;
                vec![Tok::Group(g)]
            }
            Some(_) => {
                let mut b = r.statement();
                b.push(Tok::Ch(';'));
                b
            }
            None => return,
        };
        for (n, item) in items.iter().enumerate() {
            *iters += 1;
            if *iters > MAX_ITERATIONS {
                break;
            }
            let base = self.pkg.tikz.vars.len();
            let parts: Vec<&str> = if vars.len() > 1 {
                item.split('/').collect()
            } else {
                vec![item.as_str()]
            };
            for (k, v) in vars.iter().enumerate() {
                let val = parts
                    .get(k)
                    .or(parts.last())
                    .map_or("", |s| s.trim())
                    .trim_start_matches('{')
                    .trim_end_matches('}')
                    .to_string();
                self.pkg.tikz.vars.push((v.clone(), val));
            }
            if let Some((c, from)) = &count {
                self.pkg
                    .tikz
                    .vars
                    .push((c.clone(), (from + n as i64).to_string()));
            }
            for (src, dst, using) in &evaluate {
                let x = self.tikz_var(src).unwrap_or("0").to_string();
                let expr = if using.is_empty() {
                    x
                } else {
                    using.replace(&format!("\\{src}"), &format!("({x})"))
                };
                let v = math::number(&expr, &NoEnv).map_or(expr, fmt_num);
                self.pkg.tikz.vars.push((dst.clone(), v));
            }
            let t = self.tikz_subst(&body);
            let hidden = self.pkg.tikz.hidden;
            self.tikz_stmts(t, out, iters);
            self.pkg.tikz.hidden = hidden;
            self.pkg.tikz.vars.truncate(base);
        }
    }

    // ------------------------------------------------------------ paths

    /// A path command's statement (its tokens up to `;`).
    #[allow(clippy::too_many_lines)]
    fn tikz_path(&mut self, cmd: &str, toks: Vec<Tok>) -> Path {
        let mut opts = Vec::new();
        if let Some(every) = self.pkg.tikz.styles.get("every path").cloned() {
            self.tikz_opts(&every, &mut opts);
        }
        match cmd {
            "draw" => opts.push(Opt::Draw(Some(None))),
            "fill" => opts.push(Opt::Fill(Some(None))),
            "filldraw" => {
                opts.push(Opt::Fill(Some(None)));
                opts.push(Opt::Draw(Some(None)));
            }
            "shade" | "shadedraw" => {
                opts.push(Opt::Fill(Some(Some(folio_layout::Color::Gray(32_768)))));
                if cmd == "shadedraw" {
                    opts.push(Opt::Draw(Some(None)));
                }
            }
            "clip" => opts.push(Opt::Clip),
            "useasboundingbox" => opts.push(Opt::BoundingBox),
            _ => {}
        }
        let mut items = Vec::new();
        let mut r = Rd::new(toks);
        if cmd == "node" {
            let n = self.tikz_node(&mut r, false);
            items.push(El::Node(Box::new(n), false));
        } else if cmd == "coordinate" {
            let n = self.tikz_node(&mut r, true);
            items.push(El::Node(Box::new(n), false));
        }
        // the operation waiting for its coordinate
        #[derive(Clone, Copy, PartialEq)]
        enum Op {
            Move,
            Line,
            Vh,
            Hv,
            Rect,
        }
        let mut op = Op::Move;
        while !r.done() {
            let Some(t) = r.peek() else { break };
            match t {
                Tok::Ch('[') => {
                    r.i += 1;
                    let o = r.balanced('[', ']');
                    self.tikz_opts(&o, &mut opts);
                }
                Tok::Ch('(' | '+') => {
                    let Some(c) = self.tikz_coord(&mut r) else {
                        r.i += 1;
                        continue;
                    };
                    items.push(match op {
                        Op::Move => El::Move(c),
                        Op::Line => El::Line(c),
                        Op::Vh => El::Vh(c),
                        Op::Hv => El::Hv(c),
                        Op::Rect => El::Rect(c),
                    });
                    op = Op::Move;
                }
                Tok::Ch('-') if r.ch_at(1) == Some('-') => {
                    r.i += 2;
                    op = Op::Line;
                }
                Tok::Ch('-') if r.ch_at(1) == Some('|') => {
                    r.i += 2;
                    op = Op::Hv;
                }
                Tok::Ch('|') if r.ch_at(1) == Some('-') => {
                    r.i += 2;
                    op = Op::Vh;
                }
                Tok::Ch('.') if r.ch_at(1) == Some('.') => {
                    r.i += 2;
                    if r.word() != "controls" {
                        continue;
                    }
                    let a = self.tikz_coord(&mut r);
                    let b = if r.peek_word() == "and" {
                        r.word();
                        self.tikz_coord(&mut r)
                    } else {
                        None
                    };
                    r.eat2('.', '.');
                    let end = self.tikz_coord(&mut r);
                    if let (Some(a), Some(e)) = (a, end) {
                        items.push(El::Curve(a, b, e));
                    }
                }
                Tok::Ch(c) if c.is_ascii_alphabetic() => {
                    let w = r.word();
                    match w.as_str() {
                        "to" | "edge" => {
                            let mut o = Vec::new();
                            if let Some(b) = r.bracket() {
                                self.tikz_opts(&b, &mut o);
                            }
                            let mut nodes = Vec::new();
                            while r.peek_word() == "node" {
                                r.word();
                                nodes.push(self.tikz_node(&mut r, false));
                            }
                            if let Some(target) = self.tikz_coord(&mut r) {
                                items.push(El::To {
                                    edge: w == "edge",
                                    opts: o,
                                    target,
                                    nodes,
                                });
                            }
                        }
                        "rectangle" => op = Op::Rect,
                        "circle" | "ellipse" | "arc" => {
                            let mut o = Vec::new();
                            if let Some(b) = r.bracket() {
                                self.tikz_opts(&b, &mut o);
                            }
                            let size = if r.ch() == Some('(') {
                                r.i += 1;
                                Some(self.tikz_text(&r.balanced('(', ')')))
                            } else {
                                None
                            };
                            items.push(match w.as_str() {
                                "circle" => El::Circle(o, size),
                                "ellipse" => El::Ellipse(
                                    o,
                                    size.map(|s| {
                                        let (a, b) = s.split_once(" and ").unwrap_or((&s, &s));
                                        (a.trim().to_string(), b.trim().to_string())
                                    }),
                                ),
                                _ => El::Arc(
                                    o,
                                    size.and_then(|s| {
                                        let p: Vec<&str> = s.split(':').collect();
                                        (p.len() == 3).then(|| {
                                            [
                                                p[0].trim().into(),
                                                p[1].trim().into(),
                                                p[2].trim().into(),
                                            ]
                                        })
                                    }),
                                ),
                            });
                        }
                        "grid" => {
                            let mut o = Vec::new();
                            if let Some(b) = r.bracket() {
                                self.tikz_opts(&b, &mut o);
                            }
                            if let Some(c) = self.tikz_coord(&mut r) {
                                items.push(El::Grid(o, c));
                            }
                        }
                        "cycle" => {
                            items.push(El::Cycle);
                            op = Op::Move;
                        }
                        "node" => {
                            let n = self.tikz_node(&mut r, false);
                            items.push(El::Node(Box::new(n), op != Op::Move));
                        }
                        "coordinate" => {
                            let n = self.tikz_node(&mut r, true);
                            // `coordinate[pos=t]` after a segment: on that segment
                            let on_seg = n.opts.iter().any(|o| matches!(o, Opt::Pos(_)));
                            if n.at.is_some() || on_seg {
                                items.push(El::Node(Box::new(n), false));
                            } else if let Some(name) = n.name {
                                items.push(El::Coordinate(name));
                            }
                        }
                        "plot" => {
                            if let Some(b) = r.bracket() {
                                let mut sink = Vec::new();
                                self.tikz_opts(&b, &mut sink);
                            }
                            if r.word() == "coordinates" {
                                if let Some(Tok::Group(g)) = r.peek() {
                                    r.i += 1;
                                    let mut cr = Rd::new(self.tikz_group_toks(g));
                                    let mut first = op == Op::Move;
                                    while let Some(c) = self.tikz_coord(&mut cr) {
                                        items.push(if first { El::Move(c) } else { El::Line(c) });
                                        first = false;
                                    }
                                }
                            } else if r.eat('(') {
                                // `plot (\x, {f(\x)})`: sampled, joined by lines
                                let inner = r.balanced('(', ')');
                                let mut first = op == Op::Move;
                                for c in self.tikz_plot(&inner) {
                                    items.push(if first { El::Move(c) } else { El::Line(c) });
                                    first = false;
                                }
                            }
                        }
                        "let" | "pic" | "sin" | "cos" | "parabola" | "svg" | "child"
                        | "decorate" | "foreach" => {
                            self.tikz_unsupported(&w, &format!("the path operation `{w}`"));
                        }
                        _ => {}
                    }
                }
                Tok::Group(_) | Tok::Cs(_) | Tok::Math(_) | Tok::Other(_) | Tok::Ch(_) => {
                    r.i += 1;
                }
            }
        }
        Path {
            opts,
            items,
            hidden: self.pkg.tikz.hidden,
        }
    }

    /// The sample points of `plot (expr, expr)`.
    fn tikz_plot(&mut self, inner: &[Tok]) -> Vec<Coord> {
        let (dom, samples, var) = self
            .pkg
            .tikz
            .plot
            .as_deref()
            .cloned()
            .unwrap_or_else(|| ("-5:5".to_string(), "25".to_string(), "x".to_string()));
        let (a, b) = dom.split_once(':').unwrap_or(("-5", "5"));
        let (Some(a), Some(b)) = (math::number(a, &NoEnv), math::number(b, &NoEnv)) else {
            return Vec::new();
        };
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let n = math::number(&samples, &NoEnv).map_or(25, |n| n.clamp(2.0, 1000.0) as usize);
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            #[allow(clippy::cast_precision_loss)]
            let x = a + (b - a) * i as f64 / (n - 1) as f64;
            self.pkg.tikz.vars.push((var.clone(), fmt_num(x)));
            let t = self.tikz_subst(inner);
            if let Some(kind) = self.tikz_coord_kind(&t) {
                out.push(Coord {
                    rel: Rel::Abs,
                    kind,
                });
            }
            self.pkg.tikz.vars.pop();
        }
        out
    }

    fn tikz_unsupported(&mut self, key: &str, what: &str) {
        let span = self
            .pkg
            .tikz
            .span
            .unwrap_or(folio_diag::Span::empty(folio_diag::FileId(0), 0));
        self.warn_once(
            &format!("tikz-op:{key}"),
            span,
            format!("{what} in a TikZ path is not supported (SPEC §5.11); it is left out"),
        );
    }

    /// A node: `[opts] (name) at (c) {text}`, in any order before the text
    /// (`point`: a `\coordinate`, no text).
    fn tikz_node(&mut self, r: &mut Rd, point: bool) -> PNode {
        let mut opts = Vec::new();
        if !point {
            if let Some(every) = self.pkg.tikz.styles.get("every node").cloned() {
                self.tikz_opts(&every, &mut opts);
            }
        }
        let mut name = None;
        let mut at = None;
        let mut body = Vec::new();
        let mut parts = Vec::new();
        loop {
            match r.peek() {
                Some(Tok::Ch('[')) => {
                    r.i += 1;
                    let o = r.balanced('[', ']');
                    self.tikz_opts(&o, &mut opts);
                }
                Some(Tok::Ch('(')) if name.is_none() => {
                    r.i += 1;
                    let n = r.balanced('(', ')');
                    name = Some(self.tikz_text(&n).trim().to_string());
                }
                Some(Tok::Ch('<')) => {
                    r.i += 1;
                    let _ = r.balanced('<', '>');
                }
                Some(Tok::Ch('a')) if r.peek_word() == "at" => {
                    r.word();
                    at = self.tikz_coord(r);
                }
                Some(Tok::Group(g)) if !point => {
                    r.i += 1;
                    (body, parts) = self.tikz_node_parts(g);
                    break;
                }
                _ => break,
            }
        }
        PNode {
            opts,
            name,
            at,
            body,
            parts,
            point,
        }
    }

    /// The text of a node split at `\nodepart{..}`: the first part and the others.
    fn tikz_node_parts(&mut self, g: NodeId) -> (Vec<Node>, Vec<Vec<Node>>) {
        let NodeKind::Group(children) = self.ast.kind(g) else {
            return (Vec::new(), Vec::new());
        };
        if !children
            .iter()
            .any(|&c| self.ast.command_name(c) == Some("nodepart"))
        {
            return (self.tikz_node_text(g), Vec::new());
        }
        let children = children.clone();
        let mut parts: Vec<Vec<Node>> = Vec::new();
        for chunk in children.split(|&c| self.ast.command_name(c) == Some("nodepart")) {
            parts.push(self.tikz_text_of(chunk));
        }
        let first = parts.remove(0);
        (first, parts)
    }

    /// The text of a node as document-tree nodes. Text with loop variables in it is
    /// re-read from its source with the values substituted.
    fn tikz_node_text(&mut self, g: NodeId) -> Vec<Node> {
        let NodeKind::Group(children) = self.ast.kind(g) else {
            return Vec::new();
        };
        let children = children.clone();
        self.tikz_text_of(&children)
    }

    /// Node text from AST nodes (loop variables substituted).
    fn tikz_text_of(&mut self, children: &[NodeId]) -> Vec<Node> {
        let children = children.to_vec();
        if !self.pkg.tikz.vars.is_empty() {
            let mut uses = false;
            for &c in &children {
                self.ast.walk(c, |n| {
                    let name = match self.ast.kind(n) {
                        NodeKind::Command(c) => Some(self.s(c.name)),
                        NodeKind::MathSymbol { name, .. } => Some(self.s(*name)),
                        _ => None,
                    };
                    if name.is_some_and(|n| self.tikz_var(n).is_some()) {
                        uses = true;
                    }
                });
            }
            if uses {
                let text = self.tikz_subst_source(&children);
                return self.label_nodes(&text);
            }
        }
        let mut out = Vec::new();
        self.list(&children, &mut out);
        while matches!(out.first(), Some(Node::Space | Node::ParBreak)) {
            out.remove(0);
        }
        while matches!(out.last(), Some(Node::Space | Node::ParBreak)) {
            out.pop();
        }
        out
    }

    /// The source of nodes with the loop variables replaced by their values.
    fn tikz_subst_source(&self, ids: &[NodeId]) -> String {
        let mut s = self.src(ids);
        let mut vars: Vec<&(String, String)> = self.pkg.tikz.vars.iter().collect();
        // longest names first (`\xx` before `\x`)
        vars.sort_by_key(|v| std::cmp::Reverse(v.0.len()));
        for (n, v) in vars {
            let pat = format!("\\{n}");
            let mut out = String::with_capacity(s.len());
            let mut rest = s.as_str();
            while let Some(k) = rest.find(&pat) {
                let after = &rest[k + pat.len()..];
                out.push_str(&rest[..k]);
                if after
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic())
                {
                    out.push_str(&pat);
                } else {
                    out.push_str(v);
                    // `\x` followed by a space: the space ended the name
                }
                rest = after;
            }
            out.push_str(rest);
            s = out;
        }
        s
    }

    // ------------------------------------------------------------ coordinates

    /// A coordinate `[+|++](..)` at the reader.
    fn tikz_coord(&mut self, r: &mut Rd) -> Option<Coord> {
        let save = r.i;
        let rel = if r.eat2('+', '+') {
            Rel::PlusPlus
        } else if r.eat('+') {
            Rel::Plus
        } else {
            Rel::Abs
        };
        if !r.eat('(') {
            r.i = save;
            return None;
        }
        let inner = r.balanced('(', ')');
        let kind = self.tikz_coord_kind(&inner)?;
        Some(Coord { rel, kind })
    }

    fn tikz_coord_kind(&mut self, inner: &[Tok]) -> Option<CoordKind> {
        let inner = trim_toks(inner);
        // calc: `$ .. $` is a formula in the AST
        if let [Tok::Math(id)] = inner {
            let src = self.src(&[*id]);
            let body = src.trim().trim_start_matches('$').trim_end_matches('$');
            return self.tikz_calc(body).map(CoordKind::Calc);
        }
        if inner.first() == Some(&Tok::Ch('[')) {
            let mut r = Rd::new(inner.to_vec());
            let o = r.bracket().unwrap_or_default();
            let mut opts = Vec::new();
            self.tikz_opts(&o, &mut opts);
            let kind = self.tikz_coord_kind(&r.t[r.i..])?;
            return Some(CoordKind::Opts(
                opts,
                Box::new(Coord {
                    rel: Rel::Abs,
                    kind,
                }),
            ));
        }
        let text = self.tikz_text(inner);
        Some(coord_of_text(&text))
    }

    /// A calc expression: terms `± [factor*](c)[!t!(d)]...`.
    fn tikz_calc(&mut self, s: &str) -> Option<Vec<CalcTerm>> {
        let mut terms = Vec::new();
        let b = s.as_bytes();
        let mut i = 0;
        let paren = |i: &mut usize| -> Option<String> {
            // at `(`: the balanced content
            let st = *i + 1;
            let mut depth = 0;
            while *i < b.len() {
                match b[*i] {
                    b'(' => depth += 1,
                    b')' => {
                        depth -= 1;
                        if depth == 0 {
                            *i += 1;
                            return Some(s[st..*i - 1].to_string());
                        }
                    }
                    _ => {}
                }
                *i += 1;
            }
            None
        };
        while i < b.len() {
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= b.len() {
                break;
            }
            let mut neg = false;
            if b[i] == b'+' || b[i] == b'-' {
                neg = b[i] == b'-';
                i += 1;
            }
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            // a factor before `*`
            let mut factor = None;
            if i < b.len() && b[i] != b'(' {
                let st = i;
                let mut depth = 0;
                while i < b.len() && !(b[i] == b'*' && depth == 0) {
                    match b[i] {
                        b'(' | b'{' => depth += 1,
                        b')' | b'}' => depth -= 1,
                        _ => {}
                    }
                    i += 1;
                }
                if i >= b.len() {
                    return None;
                }
                factor = Some(s[st..i].trim().trim_matches(['{', '}']).to_string());
                i += 1;
                while i < b.len() && b[i].is_ascii_whitespace() {
                    i += 1;
                }
            }
            if i >= b.len() || b[i] != b'(' {
                return None;
            }
            let base = paren(&mut i)?;
            let mut partway = Vec::new();
            while i < b.len() && b[i] == b'!' {
                let st = i + 1;
                let end = s[st..].find('!')? + st;
                let t = s[st..end].trim().to_string();
                i = end + 1;
                while i < b.len() && b[i].is_ascii_whitespace() {
                    i += 1;
                }
                if i >= b.len() || b[i] != b'(' {
                    return None;
                }
                let target = paren(&mut i)?;
                partway.push((t, coord(&target)));
            }
            terms.push(CalcTerm {
                neg,
                factor,
                base: coord(&base),
                partway,
            });
        }
        (!terms.is_empty()).then_some(terms)
    }

    // ------------------------------------------------------------ options

    /// Reads a key list into typed options.
    pub(crate) fn tikz_opts(&mut self, toks: &[Tok], out: &mut Vec<Opt>) {
        if self.pkg.tikz.depth > 20 {
            return;
        }
        self.pkg.tikz.depth += 1;
        for item in split(toks, ',') {
            let item = trim_toks(item);
            if item.is_empty() {
                continue;
            }
            // `key=value` at the first `=` outside brackets
            let mut depth = 0i32;
            let mut eq = None;
            for (k, t) in item.iter().enumerate() {
                match t {
                    Tok::Ch('[' | '(') => depth += 1,
                    Tok::Ch(']' | ')') => depth -= 1,
                    Tok::Ch('=') if depth == 0 => {
                        eq = Some(k);
                        break;
                    }
                    _ => {}
                }
            }
            let (kt, vt) = match eq {
                Some(k) => (&item[..k], Some(&item[k + 1..])),
                None => (item, None),
            };
            let key: String = self
                .tikz_value(kt)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            self.tikz_key(&key, vt, out);
        }
        self.pkg.tikz.depth -= 1;
    }

    /// Defines a style: `name/.style={..}` and `\tikzstyle{name}=[..]`.
    fn tikz_define(&mut self, name: &str, keys: &[Tok], append: bool) {
        let name = name.trim().to_string();
        let st = &mut self.pkg.tikz.styles;
        if append {
            let e = st.entry(name).or_default();
            if !e.is_empty() {
                e.push(Tok::Ch(','));
            }
            e.extend_from_slice(keys);
        } else {
            st.insert(name, keys.to_vec());
        }
    }

    #[allow(clippy::too_many_lines)]
    fn tikz_key(&mut self, key: &str, val: Option<&[Tok]>, out: &mut Vec<Opt>) {
        let vtoks = val.map_or(&[][..], trim_toks);
        let v = val.map(|t| self.tikz_value(t)).unwrap_or_default();
        // style definitions
        if let Some((name, handler)) = key.split_once("/.") {
            let body: Vec<Tok> = match vtoks {
                [Tok::Group(g)] => self.tikz_group_toks(*g),
                t => t.to_vec(),
            };
            match handler {
                "style" | "code" | "style 2 args" | "style args" | "style n args" => {
                    self.tikz_define(name, &body, false);
                }
                "append style" | "prefix style" => self.tikz_define(name, &body, true),
                "default" => {
                    self.pkg.tikz.defaults.insert(name.to_string(), v);
                }
                _ => {}
            }
            return;
        }
        if vtoks.first() == Some(&Tok::Ch('<'))
            && (matches!(
                key,
                "onslide" | "only" | "alt" | "visible on" | "uncover on" | "invisible on"
            ) || self.pkg.tikz.styles.contains_key(key))
        {
            self.tikz_overlay_key(key, vtoks, out);
            return;
        }
        if key == "nodes" || key == "every node" && val.is_some() {
            let body: Vec<Tok> = match vtoks {
                [Tok::Group(g)] => self.tikz_group_toks(*g),
                t => t.to_vec(),
            };
            self.tikz_define("every node", &body, true);
            return;
        }
        // a style named by the key
        if let Some(st) = self.pkg.tikz.styles.get(key).cloned() {
            let arg: Vec<Tok> = if val.is_some() {
                vtoks.to_vec()
            } else {
                self.pkg
                    .tikz
                    .defaults
                    .get(key)
                    .map(|d| d.chars().map(Tok::Ch).collect())
                    .unwrap_or_default()
            };
            let body = subst_param(&st, &arg);
            self.tikz_opts(&body, out);
            return;
        }
        let color = |b: &Self, s: &str| {
            b.settings
                .colors
                .eval(s)
                .ok()
                .or_else(|| b.beamer_color_expr(s))
        };
        let width = |w: &str| Opt::LineWidth(w.to_string());
        let opt = match key {
            "draw" => Opt::Draw(Some(if v.is_empty() || v == "none" {
                None
            } else {
                match color(self, &v) {
                    Some(c) => Some(c),
                    None => return self.tikz_bad_color(&v),
                }
            }))
            .fix_none(&v),
            "fill" => Opt::Fill(Some(if v.is_empty() || v == "none" {
                None
            } else {
                match color(self, &v) {
                    Some(c) => Some(c),
                    None => return self.tikz_bad_color(&v),
                }
            }))
            .fix_none(&v),
            "color" | "text" | "fill color" => match color(self, &v) {
                Some(c) if key == "text" => Opt::Text(c),
                Some(c) => Opt::Color(c),
                None => return self.tikz_bad_color(&v),
            },
            "line width" => width(&v),
            "ultra thin" => width("0.1pt"),
            "very thin" => width("0.2pt"),
            "thin" => width("0.4pt"),
            "semithick" => width("0.6pt"),
            "thick" => width("0.8pt"),
            "very thick" => width("1.2pt"),
            "ultra thick" => width("1.6pt"),
            "help lines" => {
                out.push(Opt::Color(folio_layout::Color::Gray(32_768)));
                width("0.2pt")
            }
            "solid" => Opt::Dash(Vec::new()),
            "dashed" => Opt::Dash(vec!["3pt".into(), "3pt".into()]),
            "densely dashed" => Opt::Dash(vec!["3pt".into(), "2pt".into()]),
            "loosely dashed" => Opt::Dash(vec!["3pt".into(), "6pt".into()]),
            "dotted" => Opt::Dash(vec!["\\pgflinewidth".into(), "2pt".into()]),
            "densely dotted" => Opt::Dash(vec!["\\pgflinewidth".into(), "1pt".into()]),
            "loosely dotted" => Opt::Dash(vec!["\\pgflinewidth".into(), "4pt".into()]),
            "dash dot" | "dashdotted" => Opt::Dash(vec![
                "3pt".into(),
                "2pt".into(),
                "\\pgflinewidth".into(),
                "2pt".into(),
            ]),
            "dash pattern" => {
                let mut d = Vec::new();
                let mut it = v.split_whitespace();
                while let Some(w) = it.next() {
                    if w == "on" || w == "off" {
                        if let Some(x) = it.next() {
                            d.push(x.to_string());
                        }
                    }
                }
                Opt::Dash(d)
            }
            "opacity" | "fill opacity" | "draw opacity" | "text opacity" => {
                let o = math::number(&v, &NoEnv).unwrap_or(1.0).clamp(0.0, 1.0);
                Opt::Opacity(
                    o,
                    match key {
                        "opacity" => "dft",
                        "fill opacity" => "f",
                        "draw opacity" => "d",
                        _ => "t",
                    },
                )
            }
            "arrows" => match arrows(&v) {
                Some((a, b)) => Opt::Arrows(a, b),
                None => return,
            },
            ">" => Opt::DefaultTip(tip(&v).unwrap_or(Tip::new(TipKind::To))),
            "rounded corners" => Opt::Rounded(Some(if v.is_empty() { "4pt".into() } else { v })),
            "sharp corners" => Opt::Rounded(None),
            "line cap" => Opt::Cap(match v.as_str() {
                "round" => LineCap::Round,
                "rect" => LineCap::Square,
                _ => LineCap::Butt,
            }),
            "line join" => Opt::Join(match v.as_str() {
                "round" => LineJoin::Round,
                "bevel" => LineJoin::Bevel,
                _ => LineJoin::Miter,
            }),
            "scale" => Opt::Scale(v, 'b'),
            "xscale" => Opt::Scale(v, 'x'),
            "yscale" => Opt::Scale(v, 'y'),
            "xshift" => Opt::Shift(v, 'x'),
            "yshift" => Opt::Shift(v, 'y'),
            "shift" => {
                let mut r = Rd::new(match vtoks {
                    [Tok::Group(g)] => self.tikz_group_toks(*g),
                    t => t.to_vec(),
                });
                match self.tikz_coord(&mut r) {
                    Some(c) => Opt::ShiftTo(c),
                    None => return,
                }
            }
            "rotate" => Opt::Rotate(v),
            "x" | "y" => {
                let axis = key.chars().next().unwrap_or('x');
                let mut r = Rd::new(match vtoks {
                    [Tok::Group(g)] => self.tikz_group_toks(*g),
                    t => t.to_vec(),
                });
                match self.tikz_coord(&mut r) {
                    Some(c) => Opt::Unit(axis, UnitVec::Vec(c)),
                    None => Opt::Unit(axis, UnitVec::Len(v)),
                }
            }
            "shorten >" => Opt::Shorten('>', v),
            "shorten <" => Opt::Shorten('<', v),
            "circle" => Opt::Shape(Shape::Circle),
            "rectangle" => Opt::Shape(Shape::Rect),
            "ellipse" => Opt::Shape(Shape::Ellipse),
            "diamond" => Opt::Shape(Shape::Diamond),
            "coordinate" => Opt::Shape(Shape::Point),
            "shape" => match v.as_str() {
                "circle" => Opt::Shape(Shape::Circle),
                "ellipse" => Opt::Shape(Shape::Ellipse),
                "diamond" => Opt::Shape(Shape::Diamond),
                "coordinate" => Opt::Shape(Shape::Point),
                _ => Opt::Shape(Shape::Rect),
            },
            "rectangle split" => Opt::Shape(Shape::Split),
            "rectangle split part fill" => Opt::PartFill(
                split_top(&v, ',')
                    .iter()
                    .map(|c| {
                        let c = c.trim();
                        (c != "none").then(|| color(self, c)).flatten()
                    })
                    .collect(),
            ),
            "rectangle split parts" | "rectangle split draw splits" => Opt::Ignored,
            "rounded rectangle"
            | "regular polygon"
            | "star"
            | "cylinder"
            | "trapezium"
            | "circle split"
            | "isosceles triangle"
            | "kite"
            | "signal"
            | "tape"
            | "cloud"
            | "single arrow"
            | "double arrow"
            | "semicircle"
            | "chamfered rectangle"
            | "starburst"
            | "dart"
            | "circular sector"
            | "ellipse split"
            | "forbidden sign"
            | "magnifying glass"
            | "cross out"
            | "strike out" => {
                let span = self
                    .pkg
                    .tikz
                    .span
                    .unwrap_or(folio_diag::Span::empty(folio_diag::FileId(0), 0));
                self.warn_once(
                    &format!("tikz-key:{key}"),
                    span,
                    format!("TikZ shape `{key}` is not supported (SPEC §5.11); it is drawn as a rectangle"),
                );
                Opt::Shape(Shape::Rect)
            }
            "anchor" => Opt::Anchor(v),
            "inner sep" => Opt::InnerSep(v, 'b'),
            "inner xsep" => Opt::InnerSep(v, 'x'),
            "inner ysep" => Opt::InnerSep(v, 'y'),
            "outer sep" | "outer xsep" | "outer ysep" => Opt::OuterSep(v),
            "minimum width" => Opt::MinSize(v, 'w'),
            "minimum height" => Opt::MinSize(v, 'h'),
            "minimum size" => Opt::MinSize(v, 'b'),
            "text width" => Opt::TextWidth(v),
            "align" => Opt::Align(match v.as_str() {
                "left" | "flush left" => 'l',
                "right" | "flush right" => 'r',
                "justify" => 'j',
                _ => 'c',
            }),
            "text centered" | "text badly centered" => Opt::Align('c'),
            "text ragged" | "text badly ragged" => Opt::Align('l'),
            "text ragged left" => Opt::Align('r'),
            "font" | "node font" => {
                let ids = self.tikz_cs_ids(vtoks);
                let mut nodes = Vec::new();
                self.list(&ids, &mut nodes);
                Opt::Font(nodes)
            }
            "node distance" => {
                let (a, b) = v
                    .split_once(" and ")
                    .map_or((v.as_str(), None), |(a, b)| (a, Some(b)));
                Opt::NodeDistance(a.trim().to_string(), b.map(|b| b.trim().to_string()))
            }
            "pos" => Opt::Pos(math::number(&v, &NoEnv).unwrap_or(0.5)),
            "midway" => Opt::Pos(0.5),
            "near start" => Opt::Pos(0.25),
            "near end" => Opt::Pos(0.75),
            "very near start" => Opt::Pos(0.125),
            "very near end" => Opt::Pos(0.875),
            "at start" => Opt::Pos(0.0),
            "at end" => Opt::Pos(1.0),
            "sloped" | "allow upside down" => Opt::Sloped,
            "label" | "pin" => self.tikz_label(key, vtoks),
            "bend left" | "bend right" => {
                let a = if v.is_empty() {
                    30.0
                } else {
                    math::number(&v, &NoEnv).unwrap_or(30.0)
                };
                Opt::Bend(if key == "bend left" { a } else { -a })
            }
            "out" | "in" => Opt::OutIn(
                key.chars().next().unwrap_or('o'),
                math::number(&v, &NoEnv).unwrap_or(0.0),
            ),
            "looseness" => Opt::Looseness(math::number(&v, &NoEnv).unwrap_or(1.0)),
            "loop" => Opt::Loop(90.0),
            "loop above" => Opt::Loop(90.0),
            "loop below" => Opt::Loop(270.0),
            "loop left" => Opt::Loop(180.0),
            "loop right" => Opt::Loop(0.0),
            "radius" => Opt::Radius(v, 'b'),
            "x radius" => Opt::Radius(v, 'x'),
            "y radius" => Opt::Radius(v, 'y'),
            "start angle" => Opt::Angle(v, 's'),
            "end angle" => Opt::Angle(v, 'e'),
            "delta angle" => Opt::Angle(v, 'd'),
            "step" => {
                let mut r = Rd::new(vtoks.to_vec());
                if let Some(Coord {
                    kind: CoordKind::Xy(x, y),
                    ..
                }) = self.tikz_coord(&mut r)
                {
                    out.push(Opt::Step(x, 'x'));
                    Opt::Step(y, 'y')
                } else {
                    Opt::Step(v, 'b')
                }
            }
            "xstep" => Opt::Step(v, 'x'),
            "ystep" => Opt::Step(v, 'y'),
            "baseline" => {
                if v.is_empty() {
                    Opt::Baseline(None)
                } else {
                    let mut r = Rd::new(match vtoks {
                        [Tok::Group(g)] => self.tikz_group_toks(*g),
                        t => t.to_vec(),
                    });
                    Opt::Baseline(Some(self.tikz_coord(&mut r).unwrap_or(Coord {
                        rel: Rel::Abs,
                        kind: CoordKind::Xy("0".into(), v),
                    })))
                }
            }
            "overlay" => Opt::Overlay,
            "on background layer" => Opt::Background,
            "use as bounding box" => Opt::BoundingBox,
            "aspect" => Opt::Aspect(math::number(&v, &NoEnv).unwrap_or(1.0)),
            "double" | "double distance" => Opt::Double,
            "fit" => {
                let mut r = Rd::new(match vtoks {
                    [Tok::Group(g)] => self.tikz_group_toks(*g),
                    t => t.to_vec(),
                });
                let mut cs = Vec::new();
                while let Some(c) = self.tikz_coord(&mut r) {
                    cs.push(c);
                }
                Opt::Fit(cs)
            }
            "name" => Opt::Name(v),
            // accepted: no geometric effect folio models
            "remember picture"
            | "transform shape"
            | "every picture"
            | "auto"
            | "swap"
            | "'"
            | "behind path"
            | "in front of path"
            | "postaction"
            | "preaction"
            | "trim left"
            | "trim right"
            | "execute at begin node"
            | "execute at end node"
            | "every edge"
            | "relative"
            | "shape border rotate"
            | "text depth"
            | "text height"
            | "level distance"
            | "sibling distance"
            | "grow"
            | "level"
            | "edge from parent"
            | "every label"
            | "label position"
            | "label distance"
            | "pin distance"
            | "pin edge"
            | "every pin edge"
            | "minimum"
            | "even odd rule"
            | "nonzero rule"
            | "line"
            | "mark"
            | "smooth"
            | "tension"
            | "thick lines"
            | "font size" => Opt::Ignored,
            "domain" | "samples" | "variable" => {
                let p = self
                    .pkg
                    .tikz
                    .plot
                    .get_or_insert_with(|| Box::new(("-5:5".into(), "25".into(), "x".into())));
                match key {
                    "domain" => p.0.clone_from(&v),
                    "samples" => p.1.clone_from(&v),
                    _ => p.2 = v.trim_start_matches('\\').to_string(),
                }
                Opt::Ignored
            }
            // a pattern is drawn as a light fill, a shading as a flat fill in its first
            // colour (D-044)
            "pattern" => {
                self.tikz_approx("pattern", "patterns are drawn as a light fill");
                out.push(Opt::Fill(Some(None)));
                Opt::Opacity(0.35, "f")
            }
            "decorate" | "decoration" => {
                self.tikz_approx("decoration", "decorations are drawn as plain paths");
                Opt::Ignored
            }
            "pattern color" | "ball color" | "top color" | "inner color" | "left color" => {
                if key != "pattern color" {
                    self.tikz_approx("shading", "shadings are drawn as a flat fill");
                }
                match color(self, &v) {
                    Some(c) => Opt::Fill(Some(Some(c))),
                    None => return self.tikz_bad_color(&v),
                }
            }
            "shading" | "bottom color" | "right color" | "outer color" | "middle color"
            | "shading angle" | "drop shadow" | "copy shadow" | "double copy shadow"
            | "path fading" | "fading" | "blur shadow" => Opt::Ignored,
            _ => {
                if val.is_none() {
                    if let Some(d) = direction(key) {
                        return out.push(Opt::Place(Place {
                            dir: d,
                            of: None,
                            border: true,
                            dist: None,
                        }));
                    }
                }
                if let Some(d) = key.strip_suffix(" of").and_then(direction) {
                    // the old `right of=a`: centre to centre at the node distance
                    return out.push(Opt::Place(Place {
                        dir: d,
                        of: Some(v),
                        border: false,
                        dist: None,
                    }));
                }
                if let Some(d) = direction(key) {
                    // positioning: `right=of a`, `right=1cm of a`, `above=2pt`
                    let (dist, of) = match v.split_once("of ") {
                        Some((d, o)) if d.trim().is_empty() || d.ends_with(' ') => (
                            (!d.trim().is_empty()).then(|| d.trim().to_string()),
                            Some(o.trim().to_string()),
                        ),
                        _ if v == "of" => (None, None),
                        _ => (Some(v.clone()), None),
                    };
                    return out.push(Opt::Place(Place {
                        dir: d,
                        of,
                        border: true,
                        dist,
                    }));
                }
                if val.is_none() {
                    if let Some((a, b)) = arrows(key) {
                        return out.push(Opt::Arrows(a, b));
                    }
                    if let Some(c) = color(self, key) {
                        return out.push(Opt::Color(c));
                    }
                }
                self.tikz_ignored(key, "key");
                return;
            }
        };
        out.push(opt);
    }

    /// beamer's overlay idioms in keys (SPEC §5.10.2): `onslide=<2->{keys}` (a style
    /// written `\only<#1>{\pgfkeysalso{#2}}`), `alt=<2>{a}{b}`, `visible on=<2->`.
    fn tikz_overlay_key(&mut self, key: &str, vtoks: &[Tok], out: &mut Vec<Opt>) {
        let mut r = Rd::new(vtoks.to_vec());
        r.i = 1;
        let spec = r.balanced('<', '>');
        let s = self.tikz_text(&spec);
        let on = self.beamer_tikz_spec(&s).unwrap_or(true);
        let mut groups = Vec::new();
        while let Some(Tok::Group(g)) = r.peek() {
            r.i += 1;
            groups.push(self.tikz_group_toks(g));
        }
        let pick = match key {
            "visible on" | "uncover on" => {
                if !on {
                    out.push(Opt::Hidden);
                }
                None
            }
            "invisible on" => {
                if on {
                    out.push(Opt::Hidden);
                }
                None
            }
            "alt" => groups.get(usize::from(!on)),
            _ => groups.first().filter(|_| on),
        };
        if let Some(keys) = pick.cloned() {
            self.tikz_opts(&keys, out);
        }
    }

    /// One warning for an approximated feature (D-044).
    fn tikz_approx(&mut self, key: &str, what: &str) {
        let span = self
            .pkg
            .tikz
            .span
            .unwrap_or(folio_diag::Span::empty(folio_diag::FileId(0), 0));
        self.warn_once(
            &format!("tikz-approx:{key}"),
            span,
            format!("TikZ {what} (SPEC §5.11, D-044)"),
        );
    }

    fn tikz_bad_color(&mut self, v: &str) {
        self.tikz_ignored(v, "colour");
    }

    fn tikz_ignored(&mut self, key: &str, what: &str) {
        let span = self
            .pkg
            .tikz
            .span
            .unwrap_or(folio_diag::Span::empty(folio_diag::FileId(0), 0));
        self.warn_once(
            &format!("tikz-key:{key}"),
            span,
            format!("TikZ {what} `{key}` is not supported (SPEC §5.11); it is ignored"),
        );
    }

    /// The command and group nodes among tokens (a `font=` value).
    fn tikz_cs_ids(&self, toks: &[Tok]) -> Vec<NodeId> {
        let mut out = Vec::new();
        for &t in toks {
            match t {
                Tok::Cs(id) => out.push(id),
                Tok::Group(g) => {
                    if let NodeKind::Group(c) = self.ast.kind(g) {
                        out.extend(c.iter().copied());
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// `label=[opts]pos:text`, `pin=..`.
    fn tikz_label(&mut self, key: &str, vtoks: &[Tok]) -> Opt {
        let toks: Vec<Tok> = match vtoks {
            [Tok::Group(g)] => self.tikz_group_toks(*g),
            t => t.to_vec(),
        };
        let mut r = Rd::new(toks);
        let mut opts = Vec::new();
        let pin = key == "pin";
        let every = if pin { "every pin" } else { "every label" };
        if let Some(every) = self.pkg.tikz.styles.get(every).cloned() {
            self.tikz_opts(&every, &mut opts);
        }
        // a pin's edge: `every pin edge` (pgf's default: `help lines`)
        let edge = pin.then(|| {
            let mut e = vec![
                Opt::Draw(Some(Some(folio_layout::Color::Gray(32_768)))),
                Opt::LineWidth("0.2pt".into()),
            ];
            if let Some(st) = self.pkg.tikz.styles.get("every pin edge").cloned() {
                self.tikz_opts(&st, &mut e);
            }
            e
        });
        if let Some(o) = r.bracket() {
            self.tikz_opts(&o, &mut opts);
        }
        let rest = r.t[r.i..].to_vec();
        // `pos:` before the text when it names a position or an angle
        let colon = rest.iter().position(|t| *t == Tok::Ch(':'));
        let (pos, text) = match colon {
            Some(k) => {
                let p = self.tikz_text(&rest[..k]).trim().to_string();
                if direction(&p).is_some() || math::number(&p, &NoEnv).is_some() {
                    (p, rest[k + 1..].to_vec())
                } else {
                    ("above".to_string(), rest)
                }
            }
            None => ("above".to_string(), rest),
        };
        let text = trim_toks(&text).to_vec();
        let body = match text.as_slice() {
            [Tok::Group(g)] => self.tikz_node_text(*g),
            _ => self.tikz_toks_nodes(&text),
        };
        Opt::Label(
            Box::new(PNode {
                opts,
                name: None,
                at: None,
                body,
                parts: Vec::new(),
                point: false,
            }),
            pos,
            edge,
        )
    }

    /// Text tokens as document-tree nodes (a label written without braces).
    fn tikz_toks_nodes(&mut self, toks: &[Tok]) -> Vec<Node> {
        let mut out = Vec::new();
        let mut text = String::new();
        for &t in toks {
            match t {
                Tok::Ch(c) if c.is_whitespace() => {
                    if !text.is_empty() {
                        self.push_text(&mut out, &std::mem::take(&mut text));
                    }
                    out.push(Node::Space);
                }
                Tok::Ch(c) => text.push(c),
                Tok::Group(g) => {
                    if !text.is_empty() {
                        self.push_text(&mut out, &std::mem::take(&mut text));
                    }
                    let inner = self.tikz_node_text(g);
                    out.push(Node::Group(inner));
                }
                Tok::Cs(id) | Tok::Math(id) | Tok::Other(id) => {
                    if !text.is_empty() {
                        self.push_text(&mut out, &std::mem::take(&mut text));
                    }
                    self.list(&[id], &mut out);
                }
            }
        }
        if !text.is_empty() {
            self.push_text(&mut out, &text);
        }
        out
    }
}

impl Opt {
    /// `draw=none` is "do not draw", `draw` alone "draw in the current colour".
    fn fix_none(self, v: &str) -> Opt {
        match self {
            Opt::Draw(Some(None)) if v == "none" => Opt::Draw(None),
            Opt::Fill(Some(None)) if v == "none" => Opt::Fill(None),
            o => o,
        }
    }
}

/// `true` once the inline material is complete: `\tikzstyle`'s `]`, `\tikz`'s group
/// or `;`.
fn done_inline(toks: &[Tok], style: bool) -> bool {
    let mut depth = 0i32;
    let mut seen_open = false;
    for (k, t) in toks.iter().enumerate() {
        match t {
            Tok::Ch('[') => {
                depth += 1;
                seen_open = true;
            }
            Tok::Ch(']') => {
                depth -= 1;
                if style && depth == 0 && seen_open {
                    return true;
                }
            }
            Tok::Ch(';') if !style && depth == 0 => return true,
            Tok::Group(_) if !style && depth == 0 => {
                // `\tikz[..]{..}`: a group right after the options (or at the start)
                let before = trim_toks(&toks[..k]);
                if before.is_empty() || before.last() == Some(&Tok::Ch(']')) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn trim_toks(t: &[Tok]) -> &[Tok] {
    let ws = |t: &Tok| matches!(t, Tok::Ch(c) if c.is_whitespace());
    let a = t.iter().position(|x| !ws(x)).unwrap_or(t.len());
    let b = t.iter().rposition(|x| !ws(x)).map_or(a, |b| b + 1);
    &t[a..b.max(a)]
}

/// A coordinate's text: `x,y`, `a:r`, `name[.anchor]`, `a |- b`.
pub(crate) fn coord_of_text(text: &str) -> CoordKind {
    let t = text.trim();
    let (mut depth, mut comma, mut colon) = (0i32, None, None);
    for (k, c) in t.char_indices() {
        match c {
            '{' | '(' | '[' => depth += 1,
            '}' | ')' | ']' => depth -= 1,
            ',' if depth == 0 && comma.is_none() => comma = Some(k),
            ':' if depth == 0 && colon.is_none() => colon = Some(k),
            _ => {}
        }
    }
    for (op, xfirst) in [("|-", true), ("-|", false)] {
        if let Some(k) = t.find(op) {
            let a = coord(t[..k].trim());
            let b = coord(t[k + 2..].trim());
            // `(a |- b)`: x of `a`, y of `b`; `(a -| b)`: x of `b`, y of `a`
            return CoordKind::Perp(Box::new(a), Box::new(b), xfirst);
        }
    }
    let strip = |s: &str| {
        s.trim()
            .trim_start_matches('{')
            .trim_end_matches('}')
            .trim()
            .to_string()
    };
    if let Some(k) = comma {
        return CoordKind::Xy(strip(&t[..k]), strip(&t[k + 1..]));
    }
    if let Some(k) = colon {
        return CoordKind::Polar(strip(&t[..k]), strip(&t[k + 1..]));
    }
    // `name.anchor`: the anchor is the part after the last `.` when it is a known
    // anchor or an angle
    if let Some(k) = t.rfind('.') {
        let a = t[k + 1..].trim();
        if is_anchor(a) {
            return CoordKind::Node(t[..k].trim().to_string(), Some(a.to_string()));
        }
    }
    CoordKind::Node(t.to_string(), None)
}

/// `(c)` without parentheses as a coordinate (`(a)` in calc, `a` in `a |- b`).
fn coord(s: &str) -> Coord {
    let s = s.trim();
    let s = s
        .strip_prefix('(')
        .and_then(|x| x.strip_suffix(')'))
        .unwrap_or(s);
    Coord {
        rel: Rel::Abs,
        kind: coord_of_text(s),
    }
}

/// Anchor names (and angles).
pub(crate) fn is_anchor(a: &str) -> bool {
    matches!(
        a,
        "center"
            | "north"
            | "south"
            | "east"
            | "west"
            | "north east"
            | "north west"
            | "south east"
            | "south west"
            | "base"
            | "base east"
            | "base west"
            | "mid"
            | "mid east"
            | "mid west"
            | "text"
    ) || a.parse::<f64>().is_ok()
}

/// The items of a `\foreach` list, with `...` ranges expanded.
fn foreach_items(list: &str) -> Vec<String> {
    let parts: Vec<String> = split_top(list, ',');
    let mut out: Vec<String> = Vec::new();
    let mut k = 0;
    while k < parts.len() {
        let p = parts[k].trim();
        if p == "..." && k + 1 < parts.len() && !out.is_empty() {
            let end = parts[k + 1].trim().to_string();
            let last = out.last().cloned().unwrap_or_default();
            let prev = (out.len() >= 2).then(|| out[out.len() - 2].clone());
            let num = |s: &str| math::number(s, &NoEnv);
            if let (Some(a), Some(e)) = (num(&last), num(&end)) {
                let step = prev
                    .as_deref()
                    .and_then(num)
                    .map_or(if e >= a { 1.0 } else { -1.0 }, |p| a - p);
                if step != 0.0 {
                    let mut x = a + step;
                    let mut guard = 0;
                    while (step > 0.0 && x <= e + 1e-9) || (step < 0.0 && x >= e - 1e-9) {
                        out.push(fmt_num(x));
                        x += step;
                        guard += 1;
                        if guard > MAX_ITERATIONS {
                            break;
                        }
                    }
                }
            } else if let (Some(a), Some(e)) = (last.chars().next(), end.chars().next()) {
                // letters: `a,...,e`
                let (a, e) = (a as u32, e as u32);
                for c in (a + 1)..=e {
                    if let Some(ch) = char::from_u32(c) {
                        out.push(ch.to_string());
                    }
                }
            }
            k += 2;
            continue;
        }
        if !p.is_empty() {
            out.push(p.to_string());
        }
        k += 1;
    }
    out
}

/// Splits at `sep` outside braces and parentheses.
fn split_top(s: &str, sep: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut cur = String::new();
    for c in s.chars() {
        match c {
            '{' | '(' => depth += 1,
            '}' | ')' => depth -= 1,
            _ => {}
        }
        if c == sep && depth == 0 {
            out.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    out.push(cur);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC §5.9, §5.11: in beamer, a TikZ colour may name a beamer colour's parts
    // (`alerted text.fg!40`), as beamer defines them as xcolor colours
    #[test]
    fn s5_9_beamer_colour_parts_in_tikz() {
        let c = crate::testing::compile(
            "\\documentclass{beamer}\\usepackage{tikz}\\begin{document}\\begin{frame}\n\
             \\begin{tikzpicture}\\fill[alerted text.fg!40] (0,0) rectangle (1,1);\
             \\end{tikzpicture}\n\\end{frame}\\end{document}",
        );
        assert!(!c.codes().contains(&"W0301"), "{:?}", c.codes());
    }

    // SPEC §5.11: `\foreach` lists and ranges
    #[test]
    fn s5_11_foreach_lists() {
        assert_eq!(foreach_items("1,...,4"), ["1", "2", "3", "4"]);
        assert_eq!(foreach_items("0,30,...,90"), ["0", "30", "60", "90"]);
        assert_eq!(foreach_items("a,...,d"), ["a", "b", "c", "d"]);
        assert_eq!(foreach_items("{1,2}/a, 3/b"), ["{1,2}/a", "3/b"]);
        assert_eq!(foreach_items("0.5,1,...,2"), ["0.5", "1", "1.5", "2"]);
    }

    // SPEC §5.11: arrow specifications
    #[test]
    fn s5_11_arrow_specs() {
        let k = |s: &str| arrows(s).map(|(a, b)| (a.kind, b.kind));
        assert_eq!(k("->"), Some((TipKind::None, TipKind::Default)));
        assert_eq!(k("<->"), Some((TipKind::Default, TipKind::Default)));
        assert_eq!(k("-latex"), Some((TipKind::None, TipKind::Latex)));
        assert_eq!(k("|-|"), Some((TipKind::Bar, TipKind::Bar)));
        let (_, st) = arrows("-{Stealth[length=3mm]}").unwrap_or((Tip::NONE, Tip::NONE));
        assert!(st.meta && st.kind == TipKind::Stealth);
        assert!(st.length.is_some_and(|l| (l - 8.5358).abs() < 1e-3));
        assert_eq!(arrows("dashed"), None);
        assert_eq!(arrows("draw"), None);
    }

    // SPEC §5.11: coordinate forms
    #[test]
    fn s5_11_coordinate_forms() {
        assert_eq!(coord_of_text("1, 2"), CoordKind::Xy("1".into(), "2".into()));
        assert_eq!(
            coord_of_text("30:1cm"),
            CoordKind::Polar("30".into(), "1cm".into())
        );
        assert_eq!(
            coord_of_text("a.north east"),
            CoordKind::Node("a".into(), Some("north east".into()))
        );
        assert_eq!(
            coord_of_text("a.30"),
            CoordKind::Node("a".into(), Some("30".into()))
        );
        assert_eq!(coord_of_text("x1"), CoordKind::Node("x1".into(), None));
        assert!(matches!(
            coord_of_text("a |- b"),
            CoordKind::Perp(_, _, true)
        ));
        assert_eq!(
            coord_of_text("{2*3}, 1"),
            CoordKind::Xy("2*3".into(), "1".into())
        );
    }
}
