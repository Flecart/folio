//! Structural definedness and meaning tests (SPEC §4.4): `\ifdefined`, `\ifcsname`,
//! `\ifx`, `\@ifundefined`, `\@ifpackageloaded`, `\IfFileExists`, `\@ifnextchar`,
//! `\@ifstar`.

use super::{Bound, EnvRef, Expander, Item, Meaning};
use crate::ast::{NodeId, NodeKind, UnsupportedHit};
use crate::sigtable::Unsupported;
use folio_diag::{Diagnostic, Span};
use std::rc::Rc;

/// The meaning of an `\ifx` operand.
#[derive(Debug)]
pub(super) enum TokMeaning {
    /// An undefined control sequence.
    Undefined,
    /// A built-in command (by name), `\relax` included.
    Builtin(String),
    /// A macro: its zero-argument empty form compares equal to `\@empty`.
    Macro(Rc<super::MacroDef>),
    /// A macro with an empty body and no arguments (`\@empty`, `\def\x{}`).
    Empty,
    /// A character (or a control sequence `\let` to one).
    Char(char),
    /// A math operator or other native meaning (by name).
    Other(String),
}

impl Expander<'_> {
    /// `true` if `name` (a command name without backslash) has a meaning at this point
    /// (§4.4). With `relax_undefined`, a name `\let` to `\relax` counts as undefined
    /// (`\@ifundefined`).
    pub(super) fn is_defined(&self, name: &str, relax_undefined: bool) -> bool {
        if let Some(sym) = self.out.interner.find(name) {
            match self.lookup(sym) {
                Some(Meaning::Alias(t)) => {
                    return !(relax_undefined && self.out.str(*t) == "relax");
                }
                Some(_) => return true,
                None => {}
            }
            if name.starts_with("if") && self.lookup_bool(sym).is_some() {
                return true;
            }
        }
        if let Some(stem) = name
            .strip_suffix("true")
            .or_else(|| name.strip_suffix("false"))
        {
            if let Some(k) = self.out.interner.find(&format!("if{stem}")) {
                if self.lookup_bool(k).is_some() {
                    return true;
                }
            }
        }
        if let Some(env) = name.strip_prefix("end") {
            if let Some(sym) = self.out.interner.find(env) {
                if self.lookup_env(sym).is_some() {
                    return true;
                }
            }
        }
        if let Some(sym) = self.out.interner.find(name) {
            if self.lookup_env(sym).is_some() {
                return true;
            }
        }
        if relax_undefined && name == "relax" {
            return false;
        }
        self.declared.contains(name)
            || self.sigs.command(name).is_some()
            || self.sigs.environment(name).is_some()
            || name
                .strip_prefix("end")
                .is_some_and(|e| self.sigs.environment(e).is_some())
    }

    /// The meaning of a command name for `\ifx`.
    pub(super) fn meaning_of(&self, name: &str, builtin: bool, depth: u32) -> TokMeaning {
        if depth > 32 {
            return TokMeaning::Builtin(name.to_owned());
        }
        if let Some(sym) = self.out.interner.find(name) {
            match self.lookup(sym) {
                Some(Meaning::Macro(m)) => {
                    let empty = m.body.is_empty() && m.extra.is_empty() && m.sig.args.is_empty();
                    return if empty {
                        TokMeaning::Empty
                    } else {
                        TokMeaning::Macro(m.clone())
                    };
                }
                Some(Meaning::Alias(t)) => {
                    let t = self.out.str(*t).to_owned();
                    return self.meaning_of(&t, false, depth + 1);
                }
                Some(Meaning::Char(c)) => return TokMeaning::Char(*c),
                Some(Meaning::Text(t)) => return TokMeaning::Other(format!("text:{t}")),
                Some(Meaning::MathOp { .. }) => return TokMeaning::Other(format!("op:{name}")),
                None => {}
            }
        }
        if matches!(name, "@empty" | "empty") {
            return TokMeaning::Empty;
        }
        if builtin || self.is_defined(name, false) {
            TokMeaning::Builtin(name.to_owned())
        } else {
            TokMeaning::Undefined
        }
    }

    /// The meaning of one `\ifx` operand node; `None` if it cannot be decided.
    fn operand_meaning(&self, id: NodeId, env: &EnvRef, depth: u32) -> Option<TokMeaning> {
        match self.src.kind(id) {
            NodeKind::Command(c) => Some(self.meaning_of(self.src.str(c.name), c.known, 0)),
            NodeKind::Text(t) => self.src.str(*t).chars().next().map(TokMeaning::Char),
            NodeKind::Tilde => Some(TokMeaning::Builtin("~".into())),
            NodeKind::Param { number, depth: d } if depth < 8 => {
                let mut cur = env.clone();
                while let Some(b) = cur.clone() {
                    if b.level == *d {
                        return match b.args.get(*number as usize - 1)? {
                            Bound::Nodes(n, aenv) => {
                                let first = *n
                                    .iter()
                                    .find(|&&x| !matches!(self.src.kind(x), NodeKind::Space))?;
                                self.operand_meaning(first, aenv, depth + 1)
                            }
                            _ => None,
                        };
                    }
                    if b.level < *d {
                        break;
                    }
                    cur.clone_from(&b.parent);
                }
                None
            }
            _ => None,
        }
    }

    fn meanings_equal(&self, a: &TokMeaning, b: &TokMeaning) -> bool {
        match (a, b) {
            (TokMeaning::Undefined, TokMeaning::Undefined)
            | (TokMeaning::Empty, TokMeaning::Empty) => true,
            (TokMeaning::Builtin(x), TokMeaning::Builtin(y))
            | (TokMeaning::Other(x), TokMeaning::Other(y)) => x == y,
            (TokMeaning::Char(x), TokMeaning::Char(y)) => x == y,
            (TokMeaning::Macro(x), TokMeaning::Macro(y)) => {
                Rc::ptr_eq(x, y)
                    || (x.sig == y.sig
                        && x.extra.is_empty()
                        && y.extra.is_empty()
                        && crate::print_nodes(self.src, &x.body)
                            == crate::print_nodes(self.src, &y.body))
            }
            _ => false,
        }
    }

    /// Decides a structural conditional (§4.4); `None` if undecidable.
    pub(super) fn decide_test(
        &mut self,
        kind: crate::sigtable::CondKind,
        test: &[NodeId],
        env: &EnvRef,
        cx: &super::Ctxt,
    ) -> Option<bool> {
        use crate::sigtable::CondKind;
        match kind {
            CondKind::Defined => {
                let &[id] = test else { return None };
                match self.src.kind(id) {
                    NodeKind::Command(c) => {
                        let n = self.src.str(c.name).to_owned();
                        Some(c.known || self.is_defined(&n, false))
                    }
                    NodeKind::Param { .. } => match self.operand_meaning(id, env, 0)? {
                        TokMeaning::Undefined => Some(false),
                        TokMeaning::Char(_) => None,
                        _ => Some(true),
                    },
                    _ => None,
                }
            }
            CondKind::Csname => {
                let mut v = Vec::new();
                self.expand_list(test, env, false, &mut v, cx);
                // `\thex`/`\arabic{x}` of a counter whose value is known: its digits
                let mut name = String::new();
                for &n in &v {
                    match self.out.kind(n) {
                        NodeKind::Command(c) => {
                            let cn = self.out.str(c.name);
                            let ctr = if let Some(x) = cn.strip_prefix("the") {
                                Some(x.to_owned())
                            } else if cn == "arabic" {
                                c.args
                                    .first()
                                    .and_then(crate::ast::Arg::nodes)
                                    .and_then(|a| self.out.plain_text(a))
                            } else {
                                None
                            };
                            let val = ctr.and_then(|x| self.counter_vals.get(x.trim()).copied())?;
                            name.push_str(&val.to_string());
                        }
                        _ => name.push_str(&self.out.plain_text(&[n])?),
                    }
                }
                Some(self.is_defined(name.trim(), false))
            }
            CondKind::Ifx => {
                let &[a, b] = test else { return None };
                let ma = self.operand_meaning(a, env, 0)?;
                let mb = self.operand_meaning(b, env, 0)?;
                Some(self.meanings_equal(&ma, &mb))
            }
            _ => None,
        }
    }

    /// Reports a conditional the expander cannot decide (§9.3, `W0107`).
    pub(super) fn report_undecidable(&mut self, name: &str, span: Span) {
        let sym = self.sym(name);
        self.out.stats.unsupported.push(UnsupportedHit {
            kind: Unsupported::PrimitiveIf,
            name: sym,
            span,
            package: self.pkgs.last().map(|p| p.name),
        });
        self.diags.push(
            Diagnostic::new(
                Unsupported::PrimitiveIf.code(),
                format!("`\\{name}` cannot be decided here (primitive \\if)"),
            )
            .with_primary(span, "")
            .with_note(
                "SPEC §4.4/§9.3: with --fallback=auto the document is compiled with an installed pdflatex",
            ),
        );
    }

    /// `\@ifnextchar\cs{T}{F}`: the next item on `stack` (after spaces) is the command
    /// `\name`.
    pub(super) fn next_command_is(&mut self, name: &str, stack: &mut Vec<Item>) -> bool {
        while let Some(Item::Node(id, ..)) = stack.last() {
            if matches!(self.src.kind(*id), NodeKind::Space | NodeKind::Comment(_)) {
                stack.pop();
            } else {
                break;
            }
        }
        match stack.last() {
            Some(Item::Node(id, ..)) => matches!(self.src.kind(*id),
                NodeKind::Command(k) if self.src.str(k.name) == name),
            _ => false,
        }
    }

    /// `\@ifnextchar c{T}{F}` / `\@ifstar{T}{F}`: looks at the next item on `stack`
    /// after skipping spaces. With `consume`, a matching character is removed.
    pub(super) fn next_char_is(&mut self, c: char, stack: &mut Vec<Item>, consume: bool) -> bool {
        while let Some(Item::Node(id, ..)) = stack.last() {
            if matches!(self.src.kind(*id), NodeKind::Space | NodeKind::Comment(_)) {
                stack.pop();
            } else {
                break;
            }
        }
        let Some(top) = stack.last() else {
            return false;
        };
        match top {
            Item::Node(id, ..) => {
                let NodeKind::Text(t) = self.src.kind(*id) else {
                    return false;
                };
                let t = self.src.str(*t);
                if !t.starts_with(c) {
                    return false;
                }
                if consume {
                    let rest = t[c.len_utf8()..].to_owned();
                    let span = self.src.span(*id);
                    if let Some(Item::Node(_, _, cx)) = stack.pop() {
                        if !rest.is_empty() {
                            let s = self.sym(&rest);
                            stack.push(Item::Text(s, span, cx));
                        }
                    }
                }
                true
            }
            Item::Text(s, span, _) => {
                let t = self.out.str(*s);
                if !t.starts_with(c) {
                    return false;
                }
                if consume {
                    let rest = t[c.len_utf8()..].to_owned();
                    let span = *span;
                    if let Some(Item::Text(_, _, cx)) = stack.pop() {
                        if !rest.is_empty() {
                            let s = self.sym(&rest);
                            stack.push(Item::Text(s, span, cx));
                        }
                    }
                }
                true
            }
            Item::Leftover(a, ..) => {
                c == '[' && a.shape == crate::ast::ArgShape::Bracket && !consume
            }
        }
    }
}
