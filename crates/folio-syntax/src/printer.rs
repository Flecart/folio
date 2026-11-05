//! Pretty-printer: [`Ast`] → LaTeX source.
//!
//! The output is canonical rather than byte-identical: mandatory arguments and scripts
//! are always braced, `\frac12` prints as `\frac{1}{2}`, and comments in argument
//! positions are gone. The guarantee (checked by property tests) is that re-parsing the
//! output gives the same tree: `parse(print(ast)) == ast` up to spans.

use crate::ast::{Arg, ArgShape, ArgValue, AssignOp, Ast, LetTarget, MathDelim, NodeId, NodeKind};
use crate::sigtable::DefForm;

/// Prints the whole AST as LaTeX source. `at_letter` must match the parse (true for
/// `.sty`/`.cls` files).
pub fn print(ast: &Ast, at_letter: bool) -> String {
    let mut p = Printer {
        ast,
        out: String::new(),
        sep: false,
        at_letter,
        expl: false,
        depth: 0,
    };
    p.node(ast.root);
    p.out
}

/// Prints a node list as LaTeX source.
pub fn print_nodes(ast: &Ast, ids: &[NodeId]) -> String {
    let mut p = Printer {
        ast,
        out: String::new(),
        sep: false,
        at_letter: false,
        expl: false,
        depth: 0,
    };
    p.nodes(ids);
    p.out
}

struct Printer<'a> {
    ast: &'a Ast,
    out: String,
    /// The last thing written was a control word: a following letter needs a space.
    sep: bool,
    at_letter: bool,
    expl: bool,
    /// Nesting depth of the node being printed (bounded: a pathological tree never
    /// overflows the stack, SPEC §5.8).
    depth: u32,
}

/// Deeper nodes are not printed.
const MAX_PRINT_DEPTH: u32 = 400;

impl Printer<'_> {
    fn is_letter(&self, c: char) -> bool {
        c.is_ascii_alphabetic()
            || (c == '@' && self.at_letter)
            || ((c == '_' || c == ':') && self.expl)
    }

    fn raw(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        if self.sep {
            if let Some(c) = s.chars().next() {
                if self.is_letter(c) {
                    self.out.push(' ');
                }
            }
        }
        self.sep = false;
        self.out.push_str(s);
    }

    fn cs(&mut self, name: &str) {
        self.raw("\\");
        self.out.push_str(name);
        match name {
            "makeatletter" => self.at_letter = true,
            "makeatother" => self.at_letter = false,
            "ExplSyntaxOn" => self.expl = true,
            "ExplSyntaxOff" => self.expl = false,
            _ => {}
        }
        self.sep = !name.is_empty() && name.chars().all(|c| self.is_letter(c));
    }

    fn nodes(&mut self, ids: &[NodeId]) {
        for &id in ids {
            self.node(id);
        }
    }

    fn braced(&mut self, ids: &[NodeId]) {
        self.raw("{");
        self.nodes(ids);
        self.raw("}");
    }

    fn args(&mut self, args: &[Arg]) {
        for a in args {
            match (&a.value, a.shape) {
                (ArgValue::Bool(true), ArgShape::Star) => self.raw("*"),
                (ArgValue::Bool(true), ArgShape::Token(c)) => self.raw(&c.to_string()),
                (ArgValue::Absent | ArgValue::Bool(_), _) => {}
                (ArgValue::Verbatim(s), ArgShape::Verbatim(c)) => {
                    let text = self.ast.str(*s).to_owned();
                    if c == '{' {
                        self.raw("{");
                        self.out.push_str(&text);
                        self.out.push('}');
                    } else {
                        self.raw(&c.to_string());
                        self.out.push_str(&text);
                        self.out.push(c);
                    }
                }
                (ArgValue::Verbatim(s), _) => {
                    let text = self.ast.str(*s).to_owned();
                    self.raw("{");
                    self.out.push_str(&text);
                    self.out.push('}');
                }
                (ArgValue::Nodes(n), shape) => match shape {
                    ArgShape::Bracket => {
                        self.raw("[");
                        self.nodes(n);
                        self.raw("]");
                    }
                    ArgShape::Delimited(o, c) => {
                        self.raw(&o.to_string());
                        self.nodes(n);
                        self.raw(&c.to_string());
                    }
                    ArgShape::Embellishment(c) => {
                        self.raw(&c.to_string());
                        self.braced(n);
                    }
                    _ => self.braced(n),
                },
            }
        }
    }

    fn node(&mut self, id: NodeId) {
        if self.depth >= MAX_PRINT_DEPTH {
            return;
        }
        self.depth += 1;
        self.node_inner(id);
        self.depth -= 1;
    }

    #[allow(clippy::too_many_lines)] // one arm per node kind
    fn node_inner(&mut self, id: NodeId) {
        let ast = self.ast;
        match ast.kind(id) {
            NodeKind::Root(c) | NodeKind::Cell(c) => self.nodes(c),
            NodeKind::Text(t) => {
                // inside \ExplSyntaxOn whitespace is ignored, so two text runs need a
                // separator to stay two runs
                if self.expl
                    && self
                        .out
                        .ends_with(|c: char| !c.is_whitespace() && !"\\{}$&#^~%".contains(c))
                {
                    self.out.push(' ');
                }
                self.raw(ast.str(*t));
            }
            NodeKind::Space => self.raw(" "),
            NodeKind::ParBreak => self.raw("\n\n"),
            NodeKind::Tilde => self.raw("~"),
            NodeKind::Comment(c) => {
                self.raw("%");
                self.out.push_str(ast.str(*c));
                self.out.push('\n');
            }
            NodeKind::Group(c) => self.braced(c),
            NodeKind::Command(c) => {
                self.cs(ast.str(c.name));
                self.args(&c.args);
            }
            NodeKind::Environment(e) => {
                let name = ast.str(e.name);
                self.cs("begin");
                self.raw("{");
                self.out.push_str(name);
                self.out.push('}');
                self.args(&e.args);
                self.nodes(&e.body);
                if !e.dangling {
                    self.cs("end");
                    self.raw("{");
                    self.out.push_str(name);
                    self.out.push('}');
                }
            }
            NodeKind::Math(m) => {
                let (o, c) = match m.delim {
                    MathDelim::Dollar => ("$", "$"),
                    MathDelim::DoubleDollar => ("$$", "$$"),
                    MathDelim::Paren => ("\\(", "\\)"),
                    MathDelim::Bracket => ("\\[", "\\]"),
                };
                self.raw(o);
                if m.delim == MathDelim::Dollar && m.body.is_empty() {
                    // `$$` would start display math
                    self.out.push(' ');
                }
                self.nodes(&m.body);
                if !m.dangling {
                    self.raw(c);
                }
            }
            NodeKind::VerbatimText(t) => {
                self.sep = false;
                self.out.push_str(ast.str(*t));
            }
            NodeKind::Rows(rows) => self.nodes(rows),
            NodeKind::Row(r) => {
                for (i, &c) in r.cells.iter().enumerate() {
                    if i > 0 {
                        self.raw("&");
                    }
                    self.node(c);
                }
                if let Some(e) = r.end {
                    self.node(e);
                }
            }
            NodeKind::AlignMark => self.raw("&"),
            NodeKind::Param { number, depth } => {
                let hashes = "#".repeat(1usize << (*depth).min(7));
                self.raw(&format!("{hashes}{number}"));
            }
            NodeKind::MathChar { ch, .. } => self.raw(&ch.to_string()),
            NodeKind::MathSymbol { name, .. } => self.cs(ast.str(*name)),
            NodeKind::Scripts(s) => {
                if let Some(b) = s.base {
                    self.node(b);
                }
                match s.limits {
                    Some(true) => self.cs("limits"),
                    Some(false) => self.cs("nolimits"),
                    None => {}
                }
                for _ in 0..s.primes {
                    self.raw("'");
                }
                if let Some(v) = &s.sup {
                    self.raw("^");
                    self.braced(v);
                }
                if let Some(v) = &s.sub {
                    self.raw("_");
                    self.braced(v);
                }
            }
            NodeKind::LeftRight(l) => {
                self.cs("left");
                self.delim(ast.str(l.left.text));
                for (i, seg) in l.segments.iter().enumerate() {
                    if i > 0 {
                        if let Some(m) = l.middles.get(i - 1) {
                            self.cs("middle");
                            self.delim(ast.str(m.text));
                        }
                    }
                    self.nodes(seg);
                }
                if let Some(r) = &l.right {
                    self.cs("right");
                    self.delim(ast.str(r.text));
                }
            }
            NodeKind::Conditional(c) => {
                self.cs(ast.str(c.name));
                self.nodes(&c.test);
                if c.kind == crate::sigtable::CondKind::Csname {
                    self.cs("endcsname");
                }
                for (i, b) in c.branches.iter().enumerate() {
                    if i > 0 {
                        self.cs("or");
                    }
                    self.nodes(b);
                }
                if let Some(e) = &c.else_branch {
                    self.cs("else");
                    self.nodes(e);
                }
                if c.closed {
                    self.cs("fi");
                }
            }
            NodeKind::Definition(d) => self.definition(d),
            NodeKind::Let(l) => {
                if l.global {
                    self.cs("global");
                }
                self.cs(ast.str(l.cmd));
                self.cs(ast.str(l.name));
                match l.target {
                    LetTarget::Command(t) => self.cs(ast.str(t)),
                    LetTarget::Char(c) => {
                        self.raw("=");
                        self.raw(&c.to_string());
                    }
                }
            }
            NodeKind::Closer(n) => {
                let n = ast.str(*n);
                if n == "\\[" {
                    self.raw("\\]");
                } else {
                    self.cs("end");
                    self.raw("{");
                    self.out.push_str(n);
                    self.out.push('}');
                }
            }
            NodeKind::Assignment(a) => {
                let cmd = match a.op {
                    AssignOp::NewLength => "newlength",
                    AssignOp::SetLength => "setlength",
                    AssignOp::AddToLength => "addtolength",
                    AssignOp::SetToWidth => "settowidth",
                    AssignOp::SetToHeight => "settoheight",
                    AssignOp::SetToDepth => "settodepth",
                    AssignOp::NewCounter => "newcounter",
                    AssignOp::SetCounter => "setcounter",
                    AssignOp::AddToCounter => "addtocounter",
                    AssignOp::StepCounter => "stepcounter",
                    AssignOp::RefStepCounter => "refstepcounter",
                };
                if a.global {
                    self.cs("global");
                }
                self.cs(cmd);
                self.raw("{");
                let t = ast.str(a.target).to_owned();
                if matches!(
                    a.op,
                    AssignOp::NewLength
                        | AssignOp::SetLength
                        | AssignOp::AddToLength
                        | AssignOp::SetToWidth
                        | AssignOp::SetToHeight
                        | AssignOp::SetToDepth
                ) {
                    self.cs(&t);
                } else {
                    self.raw(&t);
                }
                self.raw("}");
                if !a.value.is_empty() {
                    if a.op == AssignOp::NewCounter {
                        self.raw("[");
                        self.nodes(&a.value);
                        self.raw("]");
                    } else {
                        self.braced(&a.value);
                    }
                }
            }
            NodeKind::BoolValue(b) => self.cs(if *b { "BooleanTrue" } else { "BooleanFalse" }),
            NodeKind::NoValue => self.cs("NoValue"),
        }
    }

    fn delim(&mut self, d: &str) {
        if let Some(name) = d.strip_prefix('\\') {
            self.cs(name);
        } else {
            self.raw(d);
        }
    }

    fn definition(&mut self, d: &crate::ast::Definition) {
        let ast = self.ast;
        let explicit_global =
            d.global && !matches!(d.form, DefForm::Gdef | DefForm::Xdef | DefForm::NewIf);
        if explicit_global {
            self.cs("global");
        }
        self.cs(ast.str(d.cmd));
        let name = ast.str(d.name).to_owned();
        match d.form {
            DefForm::Def | DefForm::Gdef | DefForm::Edef | DefForm::Xdef => {
                self.cs(&name);
                if let Some(t) = d.sig_text {
                    self.raw(ast.str(t));
                }
                self.braced(&d.body);
            }
            DefForm::NewIf => self.cs(&name),
            DefForm::MathOperator => {
                if d.star {
                    self.raw("*");
                }
                self.raw("{");
                self.cs(&name);
                self.raw("}");
                self.braced(&d.body);
            }
            DefForm::Let => {}
            f if f.is_environment() => {
                if d.star {
                    self.raw("*");
                }
                self.raw("{");
                self.out.push_str(&name);
                self.out.push('}');
                self.sig_part(d);
                self.braced(&d.body);
                self.braced(&d.end_body);
            }
            _ => {
                if d.star {
                    self.raw("*");
                }
                self.raw("{");
                self.cs(&name);
                self.raw("}");
                self.sig_part(d);
                self.braced(&d.body);
            }
        }
    }

    fn sig_part(&mut self, d: &crate::ast::Definition) {
        if d.form.is_xparse() {
            self.raw("{");
            if let Some(t) = d.sig_text {
                self.out.push_str(self.ast.str(t));
            }
            self.out.push('}');
            return;
        }
        if let Some(n) = d.nargs {
            self.raw(&format!("[{n}]"));
            if let Some(Some(def)) = d.defaults.first() {
                self.raw("[");
                self.nodes(def);
                self.raw("]");
            }
        }
    }
}
