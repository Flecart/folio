//! TeX's keyword syntax for lengths (SPEC §4.5, §5.8): direct register assignments
//! (`\parindent 0pt`, `\textheight 9.0 true in`, `\topsep 4\p@ \@plus 1\p@`,
//! `\labelwidth\leftmarginii`), `\advance\reg by <glue>`, and the vertical primitives
//! `\vskip <glue>`, `\hskip <glue>` and `\hrule height <dimen>`. The glue is read from
//! the items that follow in the expanded sequence.

use super::{Expander, Item, Meaning};
use crate::ast::{
    Arg, ArgShape, ArgValue, AssignOp, AssignValue, Assignment, Command, NodeId, NodeKind,
};
use folio_diag::Span;

/// LaTeX's dimen and skip parameters (those a class or package sets directly).
const LENGTH_REGISTERS: &[&str] = &[
    "parindent",
    "parskip",
    "baselineskip",
    "leftskip",
    "rightskip",
    "textwidth",
    "textheight",
    "linewidth",
    "columnwidth",
    "hsize",
    "vsize",
    "oddsidemargin",
    "evensidemargin",
    "hoffset",
    "voffset",
    "topmargin",
    "headheight",
    "headsep",
    "footskip",
    "marginparwidth",
    "marginparsep",
    "marginparpush",
    "topskip",
    "footnotesep",
    "columnsep",
    "columnseprule",
    "tabcolsep",
    "arraycolsep",
    "arrayrulewidth",
    "doublerulesep",
    "fboxsep",
    "fboxrule",
    "unitlength",
    "itemsep",
    "topsep",
    "partopsep",
    "parsep",
    "leftmargin",
    "leftmargini",
    "leftmarginii",
    "leftmarginiii",
    "leftmarginiv",
    "leftmarginv",
    "leftmarginvi",
    "rightmargin",
    "labelwidth",
    "labelsep",
    "itemindent",
    "listparindent",
    "abovedisplayskip",
    "belowdisplayskip",
    "abovedisplayshortskip",
    "belowdisplayshortskip",
    "jot",
    "mathindent",
    "floatsep",
    "textfloatsep",
    "intextsep",
    "dblfloatsep",
    "dbltextfloatsep",
    "abovecaptionskip",
    "belowcaptionskip",
    "emergencystretch",
    "hfuzz",
    "vfuzz",
    "lineskip",
    "lineskiplimit",
    "parfillskip",
    "maxdepth",
    "splittopskip",
    "paperwidth",
    "paperheight",
    "smallskipamount",
    "medskipamount",
    "bigskipamount",
];

#[derive(Clone, Debug)]
enum Piece {
    /// A character of a text item: (item index, byte offset of the next character).
    Char(char, usize, usize),
    /// A register: (name, item index).
    Reg(String, usize),
}

struct Scan<'p> {
    p: &'p [Piece],
    i: usize,
    /// One past the furthest piece looked at: a scan of a cut-off [`Expander::pieces`]
    /// list is only valid if it never looked past the end.
    seen: std::cell::Cell<usize>,
}

impl<'p> Scan<'p> {
    fn new(p: &'p [Piece]) -> Scan<'p> {
        Scan {
            p,
            i: 0,
            seen: std::cell::Cell::new(0),
        }
    }

    fn get(&self) -> Option<&'p Piece> {
        self.seen.set(self.seen.get().max(self.i + 1));
        self.p.get(self.i)
    }
}

/// The characters [`Expander::take_glue`] splits off the items that follow at first: a
/// glue specification is far shorter, and a long text item would otherwise be split
/// whole at every register assignment.
const GLUE_PIECES: usize = 128;

const UNITS: &[&str] = &[
    "pt", "pc", "in", "bp", "cm", "mm", "dd", "cc", "sp", "em", "ex", "px",
];

impl Scan<'_> {
    fn ch(&self) -> Option<char> {
        match self.get() {
            Some(Piece::Char(c, ..)) => Some(*c),
            _ => None,
        }
    }
    fn spaces(&mut self) {
        while self.ch().is_some_and(char::is_whitespace) {
            self.i += 1;
        }
    }
    /// Consumes keyword `kw` (case-insensitive) if it is next.
    fn keyword(&mut self, kw: &str) -> bool {
        let save = self.i;
        for k in kw.chars() {
            if self.ch().is_some_and(|c| c.eq_ignore_ascii_case(&k)) {
                self.i += 1;
            } else {
                self.i = save;
                return false;
            }
        }
        true
    }
    fn reg(&mut self) -> bool {
        if matches!(self.get(), Some(Piece::Reg(..))) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    /// `[+-]* (number [true] unit | [number] \reg)`; with `fil`, also `fil{1,3}`.
    fn dimen(&mut self, fil: bool) -> bool {
        let save = self.i;
        self.spaces();
        while matches!(self.ch(), Some('+' | '-')) {
            self.i += 1;
            self.spaces();
        }
        let n0 = self.i;
        while self
            .ch()
            .is_some_and(|c| c.is_ascii_digit() || c == '.' || c == ',')
        {
            self.i += 1;
        }
        let has_num = self.i > n0;
        self.spaces();
        if self.reg() {
            return true;
        }
        if !has_num {
            self.i = save;
            return false;
        }
        if fil && self.keyword("fil") {
            while self.keyword("l") {}
            return true;
        }
        let _ = self.keyword("true") && {
            self.spaces();
            true
        };
        if UNITS.iter().any(|u| self.keyword(u)) {
            return true;
        }
        self.i = save;
        false
    }
    /// A glue; returns the end of the longest valid prefix.
    fn glue(&mut self) -> Option<usize> {
        if !self.dimen(false) {
            return None;
        }
        let mut end = self.i;
        self.spaces();
        if self.keyword("plus") && self.dimen(true) {
            end = self.i;
        }
        self.i = end;
        self.spaces();
        if self.keyword("minus") && self.dimen(true) {
            end = self.i;
        }
        self.i = end;
        Some(end)
    }
}

impl Expander<'_> {
    /// `true` if `name` is a length register (LaTeX's or declared by `\newlength`, ...).
    pub(super) fn is_length_register(&self, name: &str) -> bool {
        // asked for every command without arguments: a set, not a scan of the list
        type Set = std::collections::HashSet<
            &'static str,
            std::hash::BuildHasherDefault<crate::sigtable::FxHasher>,
        >;
        static KNOWN: std::sync::OnceLock<Set> = std::sync::OnceLock::new();
        let known = KNOWN.get_or_init(|| LENGTH_REGISTERS.iter().copied().collect());
        known.contains(name) || self.declared.contains(name)
    }

    /// The text pieces of the items at the top of `stack` (up to a limit), and whether
    /// they were cut off at `max` pieces.
    fn pieces(&self, stack: &[Item], max: usize) -> (Vec<Piece>, bool) {
        let mut out = Vec::new();
        for (k, item) in stack.iter().rev().take(24).enumerate() {
            if out.len() >= max {
                return (out, true);
            }
            let text: Option<String> = match item {
                Item::Node(id, ..) => match self.src.kind(*id) {
                    NodeKind::Text(t) => Some(self.src.str(*t).to_owned()),
                    NodeKind::Space => Some(" ".into()),
                    NodeKind::Command(c) if c.args.is_empty() => {
                        let n = self.src.str(c.name);
                        match self.lookup(c.name) {
                            Some(Meaning::Text(t)) => Some(t.clone()),
                            None if self.is_length_register(n) => {
                                out.push(Piece::Reg(n.to_owned(), k));
                                continue;
                            }
                            _ => None,
                        }
                    }
                    _ => None,
                },
                Item::Text(s, ..) => Some(self.out.str(*s).to_owned()),
                Item::Leftover(..) => None,
            };
            let Some(t) = text else { break };
            for (off, c) in t.char_indices() {
                if out.len() >= max {
                    return (out, true);
                }
                out.push(Piece::Char(c, k, off + c.len_utf8()));
            }
        }
        (out, false)
    }

    /// Reads a glue (or, with `dimen_only`, a dimension) from the top of `stack` and
    /// returns it as output nodes (text and register commands), or `None` if what
    /// follows is not one. An `=` before it is skipped.
    pub(super) fn take_glue(
        &mut self,
        stack: &mut Vec<Item>,
        dimen_only: bool,
        skip_by: bool,
    ) -> Option<Vec<NodeId>> {
        let (pieces, cut) = self.pieces(stack, GLUE_PIECES);
        let Some((start, end)) = Self::scan_glue(&pieces, dimen_only, skip_by, cut) else {
            // the scan reached the end of the cut-off pieces: scan them all
            let (all, _) = self.pieces(stack, usize::MAX);
            let (start, end) = Self::scan_glue(&all, dimen_only, skip_by, false)?;
            return self.glue_nodes(stack, &all, start, end?);
        };
        let (start, end) = (start, end?);
        self.glue_nodes(stack, &pieces, start, end)
    }

    /// The glue (or dimension) at the start of `pieces`: its first and end piece
    /// (`None`: not one). The outer `None`: `cut` and the scan looked past the end.
    fn scan_glue(
        pieces: &[Piece],
        dimen_only: bool,
        skip_by: bool,
        cut: bool,
    ) -> Option<(usize, Option<usize>)> {
        let mut sc = Scan::new(pieces);
        let r = Self::scan_glue_in(&mut sc, dimen_only, skip_by);
        if cut && sc.seen.get() > pieces.len() {
            return None;
        }
        Some(r)
    }

    fn scan_glue_in(sc: &mut Scan<'_>, dimen_only: bool, skip_by: bool) -> (usize, Option<usize>) {
        sc.spaces();
        if sc.ch() == Some('=') {
            sc.i += 1;
        }
        if skip_by {
            sc.spaces();
            let save = sc.i;
            if !sc.keyword("by") {
                sc.i = save;
            }
        }
        let start = sc.i;
        let end = if dimen_only {
            sc.dimen(false).then_some(sc.i)
        } else {
            sc.glue()
        };
        (start, end)
    }

    /// The value nodes of `pieces[start..end]`; pops the items they came from (and
    /// splits a partly consumed text item).
    fn glue_nodes(
        &mut self,
        stack: &mut Vec<Item>,
        pieces: &[Piece],
        start: usize,
        end: usize,
    ) -> Option<Vec<NodeId>> {
        // build the value nodes from pieces[start..end]
        let span = Span::empty(self.src.file, 0);
        let mut nodes = Vec::new();
        let mut text = String::new();
        for p in &pieces[start..end] {
            match p {
                Piece::Char(c, ..) => text.push(*c),
                Piece::Reg(n, _) => {
                    if !text.trim().is_empty() {
                        let s = self.sym(text.trim());
                        nodes.push(self.emit_node(NodeKind::Text(s), span, None));
                    }
                    text.clear();
                    let sym = self.sym(n);
                    let cmd = Command {
                        name: sym,
                        args: Vec::new(),
                        known: true,
                        transparent: false,
                    };
                    nodes.push(self.emit_node(NodeKind::Command(Box::new(cmd)), span, None));
                }
            }
        }
        // `true` units: there is no magnification, so `9 true in` is `9in`
        let t = text
            .replace("true", " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .replace(" pt", "pt")
            .replace(" in", "in");
        if !t.is_empty() {
            let s = self.sym(&t);
            nodes.push(self.emit_node(NodeKind::Text(s), span, None));
        }
        // pop the consumed items; split a partly consumed text item
        let (last_item, last_off) = match end.checked_sub(1).map(|e| &pieces[e]) {
            Some(Piece::Char(_, k, off)) => (*k, Some(*off)),
            Some(Piece::Reg(_, k)) => (*k, None),
            None => return None,
        };
        for _ in 0..last_item {
            stack.pop();
        }
        let last = stack.pop()?;
        if let Some(off) = last_off {
            let (txt, span, cx) = match &last {
                Item::Node(id, _, cx) => match self.src.kind(*id) {
                    NodeKind::Text(t) => {
                        (self.src.str(*t).to_owned(), self.src.span(*id), cx.clone())
                    }
                    _ => (String::new(), span, cx.clone()),
                },
                Item::Text(s, sp, cx) => (self.out.str(*s).to_owned(), *sp, cx.clone()),
                Item::Leftover(_, _, cx) => (String::new(), span, cx.clone()),
            };
            if off < txt.len() {
                let rest = self.sym(&txt[off..]);
                stack.push(Item::Text(rest, span, cx));
            }
        }
        Some(nodes)
    }

    /// Register syntax and the vertical primitives (§4.5). Returns `true` if `c` was
    /// consumed.
    pub(super) fn primitive_command(
        &mut self,
        nm: &str,
        c: &Command,
        span: Span,
        out: &mut Vec<NodeId>,
        cx: &super::Ctxt,
        stack: &mut Vec<Item>,
    ) -> bool {
        if !c.args.is_empty() {
            return false;
        }
        let origin = cx.origin;
        match nm {
            "vskip" | "hskip" | "vspace" | "hspace" => {
                let Some(value) = self.take_glue(stack, false, false) else {
                    return false;
                };
                // \vskip keeps its name (no \vskip\z@skip after it, unlike \vspace)
                let target = match nm {
                    "vskip" => "vskip",
                    "vspace" => "vspace",
                    _ => "hspace",
                };
                if nm == "vskip" {
                    // TeX §1094: \vskip in horizontal mode ends the paragraph first
                    let par = Command {
                        name: self.sym("par"),
                        args: Vec::new(),
                        known: true,
                        transparent: false,
                    };
                    out.push(self.emit_node(NodeKind::Command(Box::new(par)), span, origin));
                }
                let cmd = Command {
                    name: self.sym(target),
                    args: vec![
                        Arg {
                            shape: ArgShape::Star,
                            value: ArgValue::Bool(false),
                            math: false,
                            span: None,
                        },
                        Arg {
                            shape: ArgShape::Brace,
                            value: ArgValue::Nodes(value),
                            math: false,
                            span: None,
                        },
                    ],
                    known: true,
                    transparent: false,
                };
                out.push(self.emit_node(NodeKind::Command(Box::new(cmd)), span, origin));
                true
            }
            "hrule" => {
                self.hrule(c, span, out, cx, stack);
                true
            }
            "advance" => {
                // \advance\reg [by] <glue>
                let Some(Item::Node(id, ..)) = stack.last() else {
                    return false;
                };
                let NodeKind::Command(t) = self.src.kind(*id) else {
                    return false;
                };
                let target = t.name;
                if !t.args.is_empty() || !self.is_length_register(self.src.str(target)) {
                    return false;
                }
                let saved = stack.pop();
                let Some(value) = self.take_glue(stack, false, true) else {
                    stack.extend(saved);
                    return false;
                };
                out.push(self.length_assignment(AssignOp::AddToLength, target, value, span, cx));
                true
            }
            // `0.5\outdent+0.46\linewidth`: a register after a factor (or a sign) is a
            // term of a length expression, not an assignment
            _ if self.is_length_register(nm)
                && self.lookup(c.name).is_none()
                && !self.after_factor(out) =>
            {
                let Some(value) = self.take_glue(stack, false, false) else {
                    return false;
                };
                out.push(self.length_assignment(AssignOp::SetLength, c.name, value, span, cx));
                true
            }
            _ => false,
        }
    }

    /// `\hrule [height h] [depth d] [width w]` → `\hrule{h}` for the document stage.
    fn hrule(
        &mut self,
        c: &Command,
        span: Span,
        out: &mut Vec<NodeId>,
        cx: &super::Ctxt,
        stack: &mut Vec<Item>,
    ) {
        let origin = cx.origin;
        // \hrule [height h] [depth d] [width w] → a full-width rule paragraph
        let mut height = None;
        let mut width = None;
        loop {
            let (pieces, _) = self.pieces(stack, usize::MAX);
            let mut sc = Scan::new(&pieces);
            sc.spaces();
            let which = ["height", "depth", "width"]
                .into_iter()
                .find(|k| sc.keyword(k));
            let Some(which) = which else { break };
            // consume the keyword by splitting the items
            let n = sc.i;
            if !self.drop_pieces(stack, &pieces, n) {
                break;
            }
            let Some(v) = self.take_glue(stack, true, false) else {
                break;
            };
            match which {
                "height" => height = Some(v),
                "width" => width = Some(v),
                _ => {}
            }
        }
        let _ = width;
        let sp = Span::empty(self.src.file, 0);
        let height = height.unwrap_or_else(|| {
            let s = self.sym("0.4pt");
            vec![self.emit_node(NodeKind::Text(s), sp, None)]
        });
        // a vertical rule of the line width: `\hrule{h}` for the document stage
        let cmd = Command {
            name: c.name,
            args: vec![Arg {
                shape: ArgShape::Brace,
                value: ArgValue::Nodes(height),
                math: false,
                span: None,
            }],
            known: true,
            transparent: false,
        };
        out.push(self.emit_node(NodeKind::Command(Box::new(cmd)), span, origin));
    }

    /// Drops the first `n` pieces (all characters) from the top of `stack`.
    fn drop_pieces(&mut self, stack: &mut Vec<Item>, pieces: &[Piece], n: usize) -> bool {
        if n == 0 {
            return true;
        }
        let Some(Piece::Char(_, k, off)) = pieces.get(n - 1) else {
            return false;
        };
        for _ in 0..*k {
            stack.pop();
        }
        let Some(last) = stack.pop() else {
            return false;
        };
        let (txt, span, cx) = match &last {
            Item::Node(id, _, cx) => match self.src.kind(*id) {
                NodeKind::Text(t) => (self.src.str(*t).to_owned(), self.src.span(*id), cx.clone()),
                _ => return true,
            },
            Item::Text(s, sp, cx) => (self.out.str(*s).to_owned(), *sp, cx.clone()),
            Item::Leftover(..) => return true,
        };
        if *off < txt.len() {
            let rest = self.sym(&txt[*off..]);
            stack.push(Item::Text(rest, span, cx));
        }
        true
    }

    /// `true` if the output so far ends in a number or a sign (`0.5`, `-`, `+`), so a
    /// register that follows is multiplied or added, not assigned.
    fn after_factor(&self, out: &[NodeId]) -> bool {
        match out.last().map(|&id| self.out.kind(id)) {
            Some(NodeKind::Text(t)) => self
                .out
                .str(*t)
                .chars()
                .last()
                .is_some_and(|ch| ch.is_ascii_digit() || matches!(ch, '.' | '-' | '+' | '*')),
            _ => false,
        }
    }

    fn length_assignment(
        &mut self,
        op: AssignOp,
        target: crate::ast::Sym,
        value: Vec<NodeId>,
        span: Span,
        cx: &super::Ctxt,
    ) -> NodeId {
        let parsed = super::glue::parse_glue(&self.out, &value).map(AssignValue::Glue);
        let global = std::mem::take(&mut self.pending_global);
        let a = Assignment {
            op,
            target,
            value,
            parsed,
            global,
        };
        self.emit_node(NodeKind::Assignment(Box::new(a)), span, cx.origin)
    }
}
