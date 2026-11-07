//! Structural definedness and meaning tests (SPEC §4.4): `\ifdefined`, `\ifcsname`,
//! `\ifx` (with TeX's token shifting for empty arguments), `\@ifundefined`,
//! `\@ifpackageloaded`, `\IfFileExists`, `\@ifnextchar`, `\@ifstar`; and the
//! reports of what the expander cannot decide (`W0107`) or meets in an expanded macro
//! body (the parser's deferred §9.3 constructs, `report_deferred`).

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

    /// The meanings of the tokens `ids` stand for, up to `want` of them (spaces skipped,
    /// a text run one character each, a parameter its argument's tokens); `None` if a
    /// node is not a single-token operand (§4.4).
    fn flat_meanings(
        &self,
        ids: &[NodeId],
        env: &EnvRef,
        depth: u32,
        want: usize,
        out: &mut Vec<TokMeaning>,
    ) -> Option<()> {
        for &id in ids {
            if out.len() >= want {
                return Some(());
            }
            match self.src.kind(id) {
                NodeKind::Space | NodeKind::Comment(_) => {}
                NodeKind::Text(t) => {
                    for ch in self.src.str(*t).chars() {
                        if out.len() < want {
                            out.push(TokMeaning::Char(ch));
                        }
                    }
                }
                NodeKind::Param { number, depth: d } if depth < 8 => {
                    let mut cur = env.clone();
                    let mut found = false;
                    while let Some(b) = cur.clone() {
                        if b.level == *d {
                            let Bound::Nodes(n, aenv) = b.args.get(*number as usize - 1)? else {
                                return None;
                            };
                            self.flat_meanings(n, aenv, depth + 1, want, out)?;
                            found = true;
                            break;
                        }
                        if b.level < *d {
                            break;
                        }
                        cur.clone_from(&b.parent);
                    }
                    if !found {
                        return None;
                    }
                }
                _ => out.push(self.operand_meaning(id, env, depth)?),
            }
        }
        Some(())
    }

    /// `\ifx A B`: compares the first two tokens of the test (§4.4). When an empty
    /// argument leaves fewer than two (`\ifx\relax#1\relax`), the next one comes from the
    /// true branch, as in TeX; the result says how many of its nodes were used.
    pub(super) fn decide_ifx(
        &self,
        c: &crate::ast::Conditional,
        env: &EnvRef,
    ) -> Option<(bool, usize)> {
        let mut m = Vec::new();
        self.flat_meanings(&c.test, env, 0, 2, &mut m)?;
        let mut used = 0;
        if m.len() < 2 {
            let branch = c.branches.first()?;
            for (i, &id) in branch.iter().enumerate() {
                match self.src.kind(id) {
                    NodeKind::Space | NodeKind::Comment(_) => {}
                    NodeKind::Command(_) => {
                        m.push(self.operand_meaning(id, env, 0)?);
                        used = i + 1;
                        break;
                    }
                    _ => return None,
                }
            }
        }
        let [a, b] = <[TokMeaning; 2]>::try_from(m).ok()?;
        Some((self.meanings_equal(&a, &b), used))
    }

    /// `\ifcase`'s number when its first token is a command whose meaning is digits
    /// (an xkeyval choice key's index), with the number of nodes it took
    /// from the first branch; `None` otherwise (§4.4).
    pub(super) fn decide_ifcase(&self, c: &crate::ast::Conditional) -> Option<(usize, usize)> {
        let branch = c.branches.first()?;
        for (i, &id) in branch.iter().enumerate() {
            match self.src.kind(id) {
                NodeKind::Space | NodeKind::Comment(_) => {}
                NodeKind::Command(cmd) => {
                    let n = self.number_meaning(cmd.name)?;
                    return Some((n, i + 1));
                }
                _ => return None,
            }
        }
        None
    }

    /// The non-negative number a command stands for when its meaning is fixed text
    /// (`\CurrentOption`-like values, an xkeyval choice key's index).
    fn number_meaning(&self, name: crate::ast::Sym) -> Option<usize> {
        let sym = self.out.interner.find(self.src.str(name))?;
        match self.lookup(sym)? {
            super::Meaning::Text(t) => t.trim().parse().ok(),
            _ => None,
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
        // a conditional of package code (run while a package executes, or a package's
        // macro used in the document) is skipped like the package's other constructs
        // (§5.8): no fallback, no warning
        if !self.pkgs.is_empty() || self.in_package_source(span) {
            let pkg = match self.pkgs.last() {
                Some(p) => p.name,
                None => self.sym("<package>"),
            };
            self.out.stats.unsupported.push(UnsupportedHit {
                kind: Unsupported::PrimitiveIf,
                name: sym,
                span,
                package: Some(pkg),
                deferred: false,
            });
            return;
        }
        self.out.stats.unsupported.push(UnsupportedHit {
            kind: Unsupported::PrimitiveIf,
            name: sym,
            span,
            package: self.pkgs.last().map(|p| p.name),
            deferred: false,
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

    /// Reports a §9.3 construct of a macro body that is being expanded in the document
    /// (the parser deferred it, SPEC §9.3).
    pub(super) fn report_deferred(&mut self, kind: Unsupported, name: crate::ast::Sym, span: Span) {
        self.out.stats.unsupported.push(UnsupportedHit {
            kind,
            name,
            span,
            package: None,
            deferred: false,
        });
        let n = self.src.str(name).to_owned();
        let msg = match kind {
            Unsupported::Catcode if n == "ExplSyntaxOn" || n == "ExplSyntaxOff" => {
                "`\\ExplSyntaxOn` changes catcodes (expl3); this region needs the fallback engine"
                    .to_owned()
            }
            _ => format!("`\\{n}` is not supported ({})", kind.describe()),
        };
        self.diags.push(
            Diagnostic::new(kind.code(), msg)
                .with_primary(span, "in a macro body expanded in the document")
                .with_note(
                    "SPEC §9.3: with --fallback=auto the document is compiled with an installed pdflatex",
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
