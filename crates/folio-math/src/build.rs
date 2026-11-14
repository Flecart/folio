//! The math list builder: folio-syntax's math AST → TeX noads (SPEC §5.6).
//!
//! This plays the part of TeX's math mode (TeX: The Program §1136–§1193)
//! together with the macro definitions of `fontmath.ltx`, `amsmath.sty`,
//! `amsopn.sty`, `amstext.sty` and `amsfonts.sty`: each command is translated
//! into the noads its LaTeX definition would produce, so that spacing,
//! italic corrections and box structure come out as in pdflatex.

// Variable names follow TeX: The Program and the LaTeX sources.
#![allow(
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::too_many_lines,
    clippy::unused_self,
    clippy::match_on_vec_items
)]

use crate::display::TagInfo;
use crate::fonts::MathFonts;
use crate::mlist::{
    ArrayKind, ArraySpec, ColAlign, ColSep, Deferred, Field, Fill, Fraction, Item, Limits, MList,
    Noad, NoadKind, StyleCode,
};
use crate::params::MathParams;
use crate::symbols::{Def, DelimCode, Fam, MathChar, SymbolSet};
use crate::MathWarning;
use folio_layout::{FontStore, Glue, Node, Order, Scaled};
use folio_syntax::ast::{ArgValue, AtomClass, Command, NodeKind};
use folio_syntax::{Ast, NodeId};
use std::sync::Arc;

/// The math list builder.
pub(crate) struct Builder<'a> {
    ast: &'a Ast,
    fonts: &'a MathFonts,
    store: &'a FontStore,
    params: &'a MathParams,
    syms: SymbolSet,
    amsmath: bool,
    /// TeX's `\fam` (−1 = `None`).
    fam: Option<Fam>,
    /// amsopn's `\newmcodes@` is in effect (`\operatorname` arguments).
    opname: bool,
    /// `\tag`, `\notag`, `\label` seen.
    pub tag: TagInfo,
    pub warnings: Vec<MathWarning>,
    depth: u32,
    /// amsmath's `\if@display` (inside `$$..$$`-like displays).
    pub display: bool,
    /// What ends the list being built (for amsmath's `\dots` look-ahead):
    /// stack of `End`.
    ends: Vec<End>,
}

/// What follows the last item of a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    /// The closing `$` of a formula or of an alignment template.
    Dollar,
    /// `\right` (or `\middle`).
    Right,
    /// A closing brace.
    Group,
}

/// The token after `\dots` and friends, as amsmath's `\mdots@@`,
/// `\extrap@` and `\rightdelim@` classify it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Next {
    Comma,
    SemiOrPeriod,
    BinRel,
    DotsI,
    RightDelim,
    End(End),
    Other,
}

/// The rule of an `\over`-like command.
#[derive(Clone, Copy)]
enum FracRule {
    /// `\over`: the default thickness.
    Default,
    /// `\atop` (zero).
    Zero,
    /// `\above`: read a dimension.
    Read,
}

/// The kinds of `\over`-like commands.
#[derive(Clone, Copy)]
struct FracCmd {
    thickness: FracRule,
    left: Option<DelimCode>,
    right: Option<DelimCode>,
}

const MAX_DEPTH: u32 = 200;

fn mc(class: u8, fam: Fam, ch: u8) -> MathChar {
    MathChar { class, fam, ch }
}

fn kind_of_class(class: u8) -> NoadKind {
    match class {
        1 => NoadKind::Op(Limits::Normal),
        2 => NoadKind::Bin,
        3 => NoadKind::Rel,
        4 => NoadKind::Open,
        5 => NoadKind::Close,
        6 => NoadKind::Punct,
        _ => NoadKind::Ord,
    }
}

fn mu(n: i32) -> Scaled {
    Scaled(n * 65536)
}

impl<'a> Builder<'a> {
    pub fn new(
        ast: &'a Ast,
        fonts: &'a MathFonts,
        store: &'a FontStore,
        params: &'a MathParams,
    ) -> Self {
        Builder {
            ast,
            fonts,
            store,
            params,
            syms: fonts.symbols,
            amsmath: fonts.config.amsmath,
            fam: None,
            opname: false,
            tag: TagInfo::default(),
            warnings: Vec::new(),
            depth: 0,
            display: false,
            ends: vec![End::Dollar],
        }
    }

    /// Builds `ids` as a list that is followed by `end`.
    pub fn list_ending(&mut self, ids: &[NodeId], end: End) -> MList {
        self.ends.push(end);
        let l = self.list(ids);
        self.ends.pop();
        l
    }

    /// Classifies the item after `ids[i]`.
    fn next_kind(&self, ids: &[NodeId], i: usize) -> Next {
        let mut k = i + 1;
        while k < ids.len()
            && matches!(
                self.ast.kind(ids[k]),
                NodeKind::Space | NodeKind::Comment(_)
            )
        {
            k += 1;
        }
        let Some(&id) = ids.get(k) else {
            return Next::End(if self.depth <= 1 {
                *self.ends.last().unwrap_or(&End::Dollar)
            } else {
                End::Group
            });
        };
        let id = match self.ast.kind(id) {
            NodeKind::Scripts(s) => match s.base {
                Some(b) => b,
                None => return Next::Other,
            },
            _ => id,
        };
        match self.ast.kind(id) {
            NodeKind::MathChar { ch, .. } => match ch {
                ',' => Next::Comma,
                ';' | '.' => Next::SemiOrPeriod,
                '+' | '=' | '<' | '>' | '-' | '*' | ':' => Next::BinRel,
                ')' | ']' => Next::RightDelim,
                _ => Next::Other,
            },
            NodeKind::MathSymbol { name, .. } => self.classify_cmd(self.ast.str(*name)),
            NodeKind::Command(c) => self.classify_cmd(self.ast.str(c.name)),
            _ => Next::Other,
        }
    }

    fn classify_cmd(&self, name: &str) -> Next {
        match name {
            "rbrack" | "}" | "rbrace" | "rangle" | "rceil" | "rfloor" | "rgroup" | "rmoustache"
            | "right" | "bigr" | "Bigr" | "biggr" | "Biggr" => Next::RightDelim,
            "int" | "oint" | "iint" | "iiint" | "iiiint" | "idotsint" => Next::DotsI,
            "not" | "sum" | "prod" | "coprod" | "bigvee" | "bigwedge" | "biguplus" | "bigcap"
            | "bigcup" | "bigotimes" | "bigoplus" | "bigodot" | "bigsqcup" | "longrightarrow"
            | "Longrightarrow" | "longleftarrow" | "Longleftarrow" | "longleftrightarrow"
            | "Longleftrightarrow" | "mapsto" | "longmapsto" | "hookrightarrow"
            | "hookleftarrow" | "iff" | "implies" | "impliedby" | "And" | "doteq" | "neq"
            | "ne" | "notin" | "cong" | "mathbin" | "mathrel" => Next::BinRel,
            n => match self.syms.command(n) {
                Some(Def::Sym(m)) if m.class == 2 || m.class == 3 => Next::BinRel,
                Some(Def::Delim(d)) if d.class == 2 || d.class == 3 => Next::BinRel,
                _ => Next::Other,
            },
        }
    }

    /// amsmath's `\dots` family (`\mdots@@`, `\extrap@`, `\dotsc`, ...).
    fn dots_cmd(&mut self, name: &str, ids: &[NodeId], i: usize, out: &mut MList) {
        let next = self.next_kind(ids, i);
        if !self.amsmath {
            self.dots(matches!(name, "cdots"), out);
            return;
        }
        let thin = |b: &Builder<'_>, out: &mut MList| out.push(Item::MuGlue(b.params.thin_mu_skip));
        // \extra@: a right delimiter or `$` (or a \DOTSX macro) asks for \,
        let extra = matches!(next, Next::RightDelim | Next::End(End::Dollar | End::Right));
        let extrap = |b: &mut Builder<'_>, centered: bool, out: &mut MList| {
            b.dots(centered, out);
            if matches!(next, Next::Comma | Next::SemiOrPeriod) || extra {
                thin(b, out);
            }
        };
        match name {
            "ldots" | "mathellipsis" | "hdots" => self.dots(false, out),
            "cdots" | "dotsb" | "dotsm" => extrap(self, true, out),
            "dotsi" => {
                out.push(Item::MuGlue(neg(self.params.thin_mu_skip)));
                self.dots(true, out);
            }
            "dotso" => extrap(self, false, out),
            "dotsc" => {
                self.dots(false, out);
                if next == Next::SemiOrPeriod || extra {
                    thin(self, out);
                }
            }
            _ => match next {
                // \dots
                Next::Comma => {
                    self.dots(false, out);
                    if extra {
                        thin(self, out);
                    }
                }
                Next::BinRel => self.dots(true, out),
                Next::DotsI => {
                    out.push(Item::MuGlue(neg(self.params.thin_mu_skip)));
                    self.dots(true, out);
                }
                _ => extrap(self, false, out),
            },
        }
    }

    // ---- lists and groups ----------------------------------------------------

    /// A math list (the contents of a formula, group or argument).
    /// Generalized fractions (`\over`, ...) split it as TeX's
    /// `math_fraction`/`fin_mlist` do.
    pub fn list(&mut self, ids: &[NodeId]) -> MList {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            self.depth -= 1;
            return MList::new();
        }
        let save_fam = self.fam;
        let mut out = MList::new();
        let mut frac: Option<(Fraction, FracCmd)> = None;
        let mut i = 0;
        while i < ids.len() {
            if let Some(fc) = self.frac_cmd(ids[i]) {
                i += 1;
                if frac.is_some() {
                    self.warnings.push(MathWarning::AmbiguousFraction);
                    continue;
                }
                let thickness = match fc.thickness {
                    FracRule::Default => None,
                    FracRule::Zero => Some(Scaled::ZERO),
                    FracRule::Read => {
                        // \above<dimen>
                        let (d, n) = self.scan_dimen_nodes(&ids[i..], false);
                        i += n;
                        Some(d.unwrap_or_default())
                    }
                };
                let num = std::mem::take(&mut out);
                frac = Some((
                    Fraction {
                        thickness,
                        num: Field::MList(num),
                        denom: Field::Empty,
                        left: fc.left.unwrap_or(DelimCode::NULL),
                        right: fc.right.unwrap_or(DelimCode::NULL),
                    },
                    fc,
                ));
                continue;
            }
            i = self.item(ids, i, &mut out);
        }
        if let Some((mut f, _)) = frac {
            f.denom = Field::MList(out);
            out = vec![Item::noad(NoadKind::Fraction(Box::new(f)), Field::Empty)];
        }
        self.fam = save_fam;
        self.depth -= 1;
        out
    }

    /// `{..}` as a field (TeX's `scan_math` of a group, with the §1186
    /// simplification of a single scriptless ord).
    pub fn group_field(&mut self, ids: &[NodeId]) -> Field {
        let l = self.list(ids);
        simplify(l)
    }

    /// `{..}` as an item of a list: a new ord noad whose nucleus is the
    /// group (§1186: a single accent noad replaces the ord).
    fn group_item(&mut self, ids: &[NodeId]) -> Item {
        let mut l = self.list(ids);
        if l.len() == 1 {
            if let Item::Noad(n) = &l[0] {
                if matches!(n.kind, NoadKind::Accent(_)) {
                    return l.remove(0);
                }
            }
        }
        Item::Noad(Box::new(Noad::new(NoadKind::Ord, simplify(l))))
    }

    /// A field from an argument with `\fam` set to `fam`.
    fn fam_field(&mut self, ids: &[NodeId], fam: Fam) -> Field {
        let save = self.fam;
        self.fam = Some(fam);
        let f = self.group_field(ids);
        self.fam = save;
        f
    }

    /// The `i`-th argument that holds nodes (skipping flags).
    fn marg<'c>(&self, c: &'c Command, n: usize) -> &'c [NodeId] {
        c.args
            .iter()
            .filter(|a| matches!(a.value, ArgValue::Nodes(_)))
            .nth(n)
            .and_then(|a| a.nodes())
            .unwrap_or(&[])
    }

    fn has_star(c: &Command) -> bool {
        c.args
            .iter()
            .any(|a| matches!(a.value, ArgValue::Bool(true)))
    }

    /// Processes `ids[i]` (and anything it consumes after it), appending to
    /// `out`. Returns the index of the next node.
    fn item(&mut self, ids: &[NodeId], i: usize, out: &mut MList) -> usize {
        let id = ids[i];
        match self.ast.kind(id) {
            NodeKind::MathChar { ch, .. } => {
                let ch = *ch;
                self.char_item(ch, out);
            }
            NodeKind::Text(t) => {
                // math text should be split by the parser; be safe
                let s = self.ast.str(*t).to_owned();
                for ch in s.chars() {
                    self.char_item(ch, out);
                }
            }
            NodeKind::Tilde => {
                // \nobreakspace: \nobreak\ (the text font's space)
                out.push(Item::Node(Node::Penalty(10000)));
                out.push(Item::Node(Node::glue(self.text_space())));
            }
            NodeKind::Group(c) => {
                let it = self.group_item(c);
                out.push(it);
            }
            NodeKind::MathSymbol { name, class } => {
                let name = self.ast.str(*name).to_owned();
                self.symbol(&name, Some(*class), out);
            }
            NodeKind::Command(c) => {
                let name = self.ast.str(c.name).to_owned();
                return self.command(&name, c, ids, i, out);
            }
            NodeKind::Scripts(s) => {
                let s = s.as_ref().clone();
                self.scripts(&s, out);
            }
            NodeKind::LeftRight(lr) => {
                let lr = lr.as_ref().clone();
                let left = self.delim(self.ast.str(lr.left.text));
                let mut l = vec![Item::noad(NoadKind::Left(left), Field::Empty)];
                for (k, seg) in lr.segments.iter().enumerate() {
                    l.extend(self.list_ending(seg, End::Right));
                    if let Some(m) = lr.middles.get(k) {
                        let d = self.delim(self.ast.str(m.text));
                        l.push(Item::noad(
                            NoadKind::Right {
                                delim: d,
                                middle: true,
                            },
                            Field::Empty,
                        ));
                    }
                }
                let right = lr
                    .right
                    .as_ref()
                    .map_or(DelimCode::NULL, |d| self.delim(self.ast.str(d.text)));
                l.push(Item::noad(
                    NoadKind::Right {
                        delim: right,
                        middle: false,
                    },
                    Field::Empty,
                ));
                out.push(Item::noad(NoadKind::Inner, Field::MList(l)));
            }
            NodeKind::Environment(e) => {
                let e = e.as_ref().clone();
                let name = self.ast.str(e.name).to_owned();
                self.environment(&name, &e, out);
            }
            NodeKind::Math(m) => {
                // nested math (recovery): typeset inline
                let body = m.body.clone();
                out.extend(self.list(&body));
            }
            NodeKind::Rows(r) | NodeKind::Cell(r) | NodeKind::Root(r) => {
                let r = r.clone();
                out.extend(self.list(&r));
            }
            NodeKind::Row(r) => {
                let cells = r.cells.clone();
                out.extend(self.list(&cells));
            }
            NodeKind::Conditional(c) => {
                if let Some(b) = c.branches.first() {
                    let b = b.clone();
                    out.extend(self.list(&b));
                }
            }
            _ => {}
        }
        i + 1
    }

    /// A math character (`MathChar` node): its mathcode.
    fn char_item(&mut self, ch: char, out: &mut MList) {
        if ch.is_whitespace() {
            return;
        }
        let m = if self.opname {
            match ch {
                '*' => mc(0, Fam::RM, 0x2A),
                '.' => mc(6, Fam::MI, 0x3A),
                '-' => mc(0, Fam::RM, 0x2D),
                '/' => mc(0, Fam::RM, 0x2F),
                ':' => mc(6, Fam::RM, 0x3A),
                '\'' => mc(0, Fam::RM, 0x27),
                c => self.syms.mathcode(c),
            }
        } else {
            self.syms.mathcode(ch)
        };
        self.push_char(m, out);
    }

    /// `set_math_char` (§1155).
    fn push_char(&mut self, m: MathChar, out: &mut MList) {
        let m = m.with_fam(self.fam);
        let kind = kind_of_class(m.class);
        out.push(Item::noad(kind, Field::Char(m)));
    }

    fn text_space(&self) -> Glue {
        let f = self.store.get(self.fonts.text_fonts[0]);
        Glue::new(f.space(), f.space_stretch(), f.space_shrink())
    }

    fn text_quad(&self) -> Scaled {
        self.store.get(self.fonts.text_fonts[0]).quad()
    }

    fn delim(&mut self, text: &str) -> DelimCode {
        let t = text.trim();
        if let Some(d) = self.syms.delimiter(t) {
            return d;
        }
        let alias = match t {
            "\\lvert" | "\\rvert" | "\\vert" => Some("|"),
            "\\|" | "\\lVert" | "\\rVert" | "\\Vert" => Some("\\Vert"),
            "\\lbrack" => Some("["),
            "\\rbrack" => Some("]"),
            "\\{" | "\\lbrace" => Some("\\lbrace"),
            "\\}" | "\\rbrace" => Some("\\rbrace"),
            _ => None,
        };
        if let Some(d) = alias.and_then(|a| self.syms.delimiter(a)) {
            return d;
        }
        if t == "\\relax" || t.is_empty() {
            return DelimCode::NULL;
        }
        self.warnings.push(MathWarning::BadDelimiter(t.to_owned()));
        DelimCode::NULL
    }

    // ---- scripts ---------------------------------------------------------------

    fn scripts(&mut self, s: &folio_syntax::ast::Scripts, out: &mut MList) {
        // `\sideset{..}{..}\op_{..}^{..}`: the scripts are the operator's limits
        if let Some(b) = s.base {
            if let NodeKind::Command(c) = self.ast.kind(b) {
                if self.ast.str(c.name) == "sideset" {
                    let c = c.as_ref().clone();
                    let item = self.sideset_item(&c, Some(s));
                    out.push(item);
                    return;
                }
            }
        }
        let mut base = match s.base {
            Some(b) => {
                let mut tmp = MList::new();
                let _ = self.item(&[b], 0, &mut tmp);
                tmp
            }
            None => Vec::new(),
        };
        // the noad the scripts attach to (§1176)
        let attach = matches!(base.last(), Some(Item::Noad(n))
            if !matches!(n.kind, NoadKind::Left(_) | NoadKind::Right { .. })
                && n.sub.is_empty() && n.sup.is_empty());
        if !attach {
            base.push(Item::noad(NoadKind::Ord, Field::Empty));
        }
        out.append(&mut base);
        let sup = if s.primes > 0 {
            let prime = self.syms.command("prime").and_then(|d| match d {
                Def::Sym(m) => Some(m),
                _ => None,
            });
            let mut l = MList::new();
            for _ in 0..s.primes {
                if let Some(p) = prime {
                    self.push_char(p, &mut l);
                }
            }
            if let Some(v) = &s.sup {
                l.extend(self.list(v));
            }
            Some(simplify(l))
        } else {
            s.sup.as_ref().map(|v| self.group_field(v))
        };
        let sub = s.sub.as_ref().map(|v| self.group_field(v));
        if let Some(Item::Noad(n)) = out.last_mut() {
            if let Some(f) = sup {
                n.sup = f;
                if n.sup.is_empty() {
                    n.sup = Field::MList(Vec::new());
                }
            }
            if let Some(f) = sub {
                n.sub = f;
                if n.sub.is_empty() {
                    n.sub = Field::MList(Vec::new());
                }
            }
            if let (Some(l), NoadKind::Op(_)) = (s.limits, &n.kind) {
                n.kind = NoadKind::Op(if l { Limits::Limits } else { Limits::NoLimits });
            }
        }
    }

    /// amsmath's `\sideset{pre}{post}\op`, with the limits `scripts` that follow it
    /// (an operator argument with its own scripts supplies them otherwise).
    fn sideset_item(&mut self, c: &Command, scripts: Option<&folio_syntax::ast::Scripts>) -> Item {
        let pre = self.list(self.marg(c, 0));
        let post = self.list(self.marg(c, 1));
        let op_ids = self.marg(c, 2).to_vec();
        let script_fields = |b: &mut Self, s: &folio_syntax::ast::Scripts| {
            let sup = s.sup.as_ref().map_or(Field::Empty, |v| b.group_field(v));
            let sub = s.sub.as_ref().map_or(Field::Empty, |v| b.group_field(v));
            (sup, sub)
        };
        let (op, mut limits) = match op_ids.as_slice() {
            [one] => match self.ast.kind(*one) {
                NodeKind::Scripts(s) => {
                    let s = s.as_ref().clone();
                    let op = s.base.map(|b| self.list(&[b])).unwrap_or_default();
                    (op, script_fields(self, &s))
                }
                _ => (self.list(&op_ids), (Field::Empty, Field::Empty)),
            },
            _ => (self.list(&op_ids), (Field::Empty, Field::Empty)),
        };
        if let Some(s) = scripts {
            limits = script_fields(self, s);
        }
        Item::Deferred(Box::new(Deferred::Sideset {
            pre,
            post,
            op,
            limits,
        }))
    }

    // ---- symbols ---------------------------------------------------------------

    /// A symbol command: a table entry or one of the composite definitions.
    fn symbol(&mut self, name: &str, class: Option<AtomClass>, out: &mut MList) {
        if let Some(e) = self.syms.package(name) {
            match e.def {
                Def::Sym(m) if m.class == 1 && e.limits.is_some() => out.push(Item::noad(
                    NoadKind::Op(e.limits.unwrap_or_default()),
                    Field::Char(m.with_fam(self.fam)),
                )),
                Def::Sym(m) => self.push_char(m, out),
                Def::Delim(d) => self.push_char(d.as_char(), out),
                Def::Accent(_) | Def::Radical(_) => {}
            }
            return;
        }
        if self.composite(name, out) {
            return;
        }
        match self.syms.command(name) {
            Some(Def::Sym(m)) => self.push_char(m, out),
            Some(Def::Delim(d)) => self.push_char(d.as_char(), out),
            Some(Def::Accent(_) | Def::Radical(_)) | None => {
                if let Some(names) = operator_name(name) {
                    self.operator(names.0, names.1, out);
                    return;
                }
                if class.is_some() {
                    self.warnings
                        .push(MathWarning::UnknownCommand(format!("\\{name}")));
                }
            }
        }
    }

    /// `\sqrtsign`'s radical code: the package's, or `\radical"270370`.
    fn sqrt_delim(&self) -> DelimCode {
        match self.syms.package("sqrtsign") {
            Some(crate::setup::Entry {
                def: Def::Radical(d),
                ..
            }) => d,
            _ => cm_sqrt_delim(),
        }
    }

    /// A large-operator symbol with its amsmath limits convention.
    fn op_symbol(&mut self, name: &str, limits: Limits, out: &mut MList) {
        if let Some(Def::Sym(m)) = self.syms.command(name) {
            out.push(Item::noad(
                NoadKind::Op(limits),
                Field::Char(m.with_fam(self.fam)),
            ));
        }
    }

    fn sym(&self, name: &str) -> Option<MathChar> {
        match self.syms.command(name) {
            Some(Def::Sym(m)) => Some(m),
            Some(Def::Delim(d)) => Some(d.as_char()),
            _ => None,
        }
    }

    fn push_sym(&mut self, name: &str, out: &mut MList) {
        if let Some(m) = self.sym(name) {
            self.push_char(m, out);
        }
    }

    /// `\joinrel` = `\mathrel{\mkern-3mu}`.
    fn joinrel(&self) -> Item {
        let k = self.syms.setup.and_then(|s| s.joinrel).unwrap_or(mu(-3));
        Item::noad(NoadKind::Rel, Field::MList(vec![Item::MuKern(k)]))
    }

    /// `\relbar` = `\mathrel{\smash-}`.
    fn relbar(&mut self) -> Item {
        let minus = self.syms.mathcode('-').with_fam(self.fam);
        let content = vec![Item::noad(NoadKind::Bin, Field::Char(minus))];
        let sm = Item::Deferred(Box::new(Deferred::Smash {
            content,
            top: true,
            bot: true,
        }));
        Item::noad(NoadKind::Rel, Field::MList(vec![sm]))
    }

    /// `\Relbar` = `\mathrel{=}`.
    fn big_relbar(&mut self) -> Item {
        let eq = self.syms.mathcode('=').with_fam(self.fam);
        Item::noad(NoadKind::Rel, Field::Char(eq))
    }

    fn thick(&self) -> Item {
        Item::MuGlue(self.params.thick_mu_skip)
    }

    /// Composite symbol definitions of `fontmath.ltx` and `amsmath.sty`.
    /// Returns `false` if `name` is not one.
    #[allow(clippy::too_many_lines)] // one arm per LaTeX definition
    fn composite(&mut self, name: &str, out: &mut MList) -> bool {
        let ams = self.amsmath;
        match name {
            // revtex (revsymb): \agt and \alt stacked over a tilde, as amssymb's
            "agt" | "alt" => {
                let sym = if name == "agt" { "gtrsim" } else { "lesssim" };
                if let Some(m) = self.sym(sym) {
                    out.push(Item::noad(NoadKind::Rel, Field::Char(m)));
                }
            }
            // large operators and their limits conventions
            "int" | "oint" => {
                let op = if name == "int" { "intop" } else { "ointop" };
                self.op_symbol(op, Limits::NoLimits, out);
            }
            "intop" | "ointop" => self.op_symbol(name, Limits::Normal, out),
            "iint" | "iiint" | "iiiint" | "idotsint" => {
                // amsmath's \MultiIntegral (with \nolimits): \intop\intkern@
                // ... \intop\ilimits@, \intkern@ = \mkern-6mu\mathchoice{\mkern-3mu}{}{}{}
                let n = match name {
                    "iint" => 2,
                    "iiint" => 3,
                    "iiiint" => 4,
                    _ => 0,
                };
                let Some(m) = self.sym("intop") else {
                    return true;
                };
                let intkern = |out: &mut MList| {
                    out.push(Item::MuKern(mu(-6)));
                    out.push(Item::Choice(Box::new([
                        vec![Item::MuKern(mu(-3))],
                        vec![],
                        vec![],
                        vec![],
                    ])));
                };
                out.push(Item::noad(NoadKind::Op(Limits::Normal), Field::Char(m)));
                if n == 0 {
                    // \intdots@
                    let mut l = MList::new();
                    self.dots(true, &mut l);
                    out.extend(l);
                } else {
                    intkern(out);
                }
                for _ in 2..n {
                    out.push(Item::noad(NoadKind::Op(Limits::Normal), Field::Char(m)));
                    intkern(out);
                }
                out.push(Item::noad(NoadKind::Op(Limits::NoLimits), Field::Char(m)));
            }
            "neq" | "ne" => {
                self.push_sym("not", out);
                let eq = self.syms.mathcode('=');
                self.push_char(eq, out);
            }
            "notin" => {
                let ov = Item::Deferred(Box::new(Deferred::Overlay { which: 1 }));
                out.push(Item::noad(NoadKind::Rel, Field::MList(vec![ov])));
            }
            "cong" => {
                let ov = Item::Deferred(Box::new(Deferred::Overlay { which: 0 }));
                out.push(Item::noad(NoadKind::Rel, Field::MList(vec![ov])));
            }
            "mapsto" => {
                self.push_sym("mapstochar", out);
                self.push_sym("rightarrow", out);
            }
            "longmapsto" => {
                self.push_sym("mapstochar", out);
                let rb = self.relbar();
                out.push(rb);
                out.push(self.joinrel());
                self.push_sym("rightarrow", out);
            }
            "longrightarrow" => {
                let rb = self.relbar();
                out.push(rb);
                out.push(self.joinrel());
                self.push_sym("rightarrow", out);
            }
            "longleftarrow" => {
                self.push_sym("leftarrow", out);
                out.push(self.joinrel());
                let rb = self.relbar();
                out.push(rb);
            }
            "Longrightarrow" => {
                let rb = self.big_relbar();
                out.push(rb);
                out.push(self.joinrel());
                self.push_sym("Rightarrow", out);
            }
            "Longleftarrow" => {
                self.push_sym("Leftarrow", out);
                out.push(self.joinrel());
                let rb = self.big_relbar();
                out.push(rb);
            }
            "longleftrightarrow" => {
                self.push_sym("leftarrow", out);
                out.push(self.joinrel());
                self.push_sym("rightarrow", out);
            }
            "Longleftrightarrow" => {
                self.push_sym("Leftarrow", out);
                out.push(self.joinrel());
                self.push_sym("Rightarrow", out);
            }
            "iff" | "implies" | "impliedby" => {
                out.push(self.thick());
                let inner = match name {
                    "iff" => "Longleftrightarrow",
                    "implies" => "Longrightarrow",
                    _ => "Longleftarrow",
                };
                self.composite(inner, out);
                out.push(self.thick());
            }
            "hookrightarrow" => {
                self.push_sym("lhook", out);
                out.push(self.joinrel());
                self.push_sym("rightarrow", out);
            }
            "hookleftarrow" => {
                self.push_sym("leftarrow", out);
                out.push(self.joinrel());
                self.push_sym("rhook", out);
            }
            "bowtie" => {
                let a = self.sym("triangleright");
                let b = self.sym("triangleleft");
                if let (Some(a), Some(b)) = (a, b) {
                    out.push(Item::noad(NoadKind::Rel, Field::Char(a)));
                    out.push(self.joinrel());
                    out.push(Item::noad(NoadKind::Rel, Field::Char(b)));
                }
            }
            "models" => {
                let bar = self.syms.mathcode('|');
                out.push(Item::noad(NoadKind::Rel, Field::Char(bar)));
                out.push(self.joinrel());
                let rb = self.big_relbar();
                out.push(rb);
            }
            "doteq" => {
                // amsmath: \mathrel{\mathop{\kern0pt =}\limits^{\textstyle.}}
                let eq = self.syms.mathcode('=');
                let nuc = vec![
                    Item::Node(Node::kern(Scaled::ZERO)),
                    Item::noad(NoadKind::Rel, Field::Char(eq)),
                ];
                let dot = self.syms.mathcode('.');
                let sup = vec![
                    Item::Style(StyleCode::T),
                    Item::noad(NoadKind::Ord, Field::Char(dot)),
                ];
                let mut op = Noad::new(NoadKind::Op(Limits::Limits), Field::MList(nuc));
                op.sup = Field::MList(sup);
                out.push(Item::noad(
                    NoadKind::Rel,
                    Field::MList(vec![Item::Noad(Box::new(op))]),
                ));
            }
            "hbar" if self.syms.setup.is_some_and(|s| s.psnfss_hbar) => self.psnfss_hbar(out),
            "hbar" if !self.syms.ams || self.syms.setup.is_some() => {
                // {\mathchar'26\mkern-9muh} (mathpazo: \mkern0.8mu first, -6.8mu)
                let (a, b) = self
                    .syms
                    .setup
                    .and_then(|s| s.hbar_kerns)
                    .unwrap_or((Scaled::ZERO, mu(-9)));
                let mut l = Vec::new();
                if a != Scaled::ZERO {
                    l.push(Item::MuKern(a));
                }
                l.extend([
                    Item::noad(NoadKind::Ord, Field::Char(mc(0, Fam::RM, 0x16))),
                    Item::MuKern(b),
                    Item::noad(NoadKind::Ord, Field::Char(mc(7, Fam::MI, b'h'))),
                ]);
                out.push(Item::noad(NoadKind::Ord, Field::MList(l)));
            }
            "surd" => {
                let l = vec![Item::noad(
                    NoadKind::Op(Limits::Normal),
                    Field::Char(mc(1, Fam::SY, 0x70)),
                )];
                out.push(Item::noad(NoadKind::Ord, Field::MList(l)));
            }
            "colon" if ams => {
                // \nobreak\mskip2mu\mathpunct{}\nonscript\mkern-\thinmuskip{:}\mskip6muplus1mu
                out.push(Item::Node(Node::Penalty(10000)));
                out.push(Item::MuGlue(Glue::fixed(mu(2))));
                out.push(Item::noad(NoadKind::Punct, Field::MList(Vec::new())));
                out.push(Item::NonScript);
                out.push(Item::MuKern(-self.params.thin_mu_skip.width));
                let colon = self.syms.mathcode(':');
                out.push(Item::noad(NoadKind::Ord, Field::Char(colon)));
                out.push(Item::MuGlue(Glue::new(mu(6), mu(1), Scaled::ZERO)));
            }
            "And" => {
                out.push(self.thick());
                out.push(Item::noad(NoadKind::Bin, Field::Char(mc(3, Fam::RM, 0x26))));
                out.push(self.thick());
            }
            "ldots" | "dots" | "dotsc" | "dotso" | "hdots" | "mathellipsis" => {
                self.dots(false, out);
            }
            "cdots" | "dotsb" | "dotsm" | "dotsi" => self.dots(true, out),
            "vdots" => {
                let v = Item::Deferred(Box::new(Deferred::Vdots));
                out.push(Item::noad(NoadKind::Ord, Field::MList(vec![v])));
            }
            "ddots" => self.ddots(out),
            "bmod" => {
                // \nonscript\mskip-\medmuskip\mkern5mu\mathbin{\operator@font mod}
                // \penalty900\mkern5mu\nonscript\mskip-\medmuskip
                out.push(Item::NonScript);
                out.push(Item::MuGlue(neg(self.params.med_mu_skip)));
                out.push(Item::MuKern(mu(5)));
                let l = self.word("mod");
                out.push(Item::noad(NoadKind::Bin, Field::MList(l)));
                out.push(Item::Node(Node::Penalty(900)));
                out.push(Item::MuKern(mu(5)));
                out.push(Item::NonScript);
                out.push(Item::MuGlue(neg(self.params.med_mu_skip)));
            }
            "mathstrut" => {
                let paren = self.syms.mathcode('(');
                let content = vec![Item::noad(NoadKind::Open, Field::Char(paren))];
                out.push(deferred(
                    NoadKind::Ord,
                    Deferred::Phantom {
                        content,
                        h: false,
                        v: true,
                    },
                ));
            }
            // \let\lbrack[ (amsmath: `\lbrack` is `\delimiter"4..` only
            // in the CM table)
            "lbrack" | "rbrack" if self.syms.setup.is_some() => {
                let m = self.syms.mathcode(if name == "lbrack" { '[' } else { ']' });
                self.push_char(m, out);
            }
            "lbrack" => self.push_char(mc(4, Fam::RM, 0x5B), out),
            "rbrack" => self.push_char(mc(5, Fam::RM, 0x5D), out),
            "lvert" | "rvert" | "lVert" | "rVert" => self.push_sym(name, out),
            "#" => self.push_char(mc(0, Fam::RM, 0x23), out),
            "&" => self.push_char(mc(0, Fam::RM, 0x26), out),
            "%" => self.push_char(mc(0, Fam::RM, 0x25), out),
            "$" => self.push_char(mc(0, Fam::RM, 0x24), out),
            "vcentcolon" | "dblcolon" | "coloneqq" | "Coloneqq" | "coloneq" | "Coloneq"
            | "eqqcolon" | "Eqqcolon" | "eqcolon" | "Eqcolon" | "colonapprox" | "Colonapprox"
            | "colonsim" | "Colonsim" | "approxcolon" | "Approxcolon" | "simcolon" | "Simcolon"
            | "colondash" | "Colondash" | "dashcolon" | "Dashcolon" => {
                self.colon_family(name, out);
            }
            "dag" | "ddag" | "S" | "P" => {
                let s = match name {
                    "dag" => "dagger",
                    "ddag" => "ddagger",
                    "S" => "mathsection",
                    _ => "mathparagraph",
                };
                self.push_sym(s, out);
            }
            _ => return false,
        }
        true
    }

    /// PSNFSS's `\hbar` (mathptmx.sty, mathpazo.sty): `{\dimen@.03em
    /// \dimen@ii.06em \mathchoice{..}{..}{..}{..}h}` with
    /// `{\lower#1\dimen@\rlap{\kern#1\dimen@ii\the#20\char22}}` per style
    /// (`#1` 1, 1, `\defaultscriptratio`, `\defaultscriptscriptratio`).
    fn psnfss_hbar(&mut self, out: &mut MList) {
        use crate::Size::{Script, ScriptScript, Text};
        let em = self.text_quad();
        let d = em.xn_over_d(3, 100);
        let dii = em.xn_over_d(6, 100);
        let branch = |b: &Builder<'_>, size: crate::Size, ratio: (i32, i32)| -> MList {
            let Some(f) = b.fonts.font(Fam::RM, size) else {
                return MList::new();
            };
            let c = b.text_char_box(f, 22);
            let inner = vec![
                Node::kern(dii.xn_over_d(ratio.0, ratio.1)),
                Node::HList(Arc::new(c)),
                Node::glue(crate::MathParams::ss_glue()),
            ];
            let mut rl = crate::engine::hpack_to(inner, Scaled::ZERO);
            rl.shift = d.xn_over_d(ratio.0, ratio.1);
            let outer = crate::engine::hpack_nat(vec![Node::HList(Arc::new(rl))]);
            vec![Item::noad(
                NoadKind::Ord,
                Field::Box(Node::HList(Arc::new(outer))),
            )]
        };
        let choice = [
            branch(self, Text, (1, 1)),
            branch(self, Text, (1, 1)),
            branch(self, Script, (7, 10)),
            branch(self, ScriptScript, (5, 10)),
        ];
        let h = self.syms.mathcode('h').with_fam(self.fam);
        let l = vec![
            Item::Choice(Box::new(choice)),
            Item::noad(NoadKind::Ord, Field::Char(h)),
        ];
        out.push(Item::noad(NoadKind::Ord, Field::MList(l)));
    }

    /// mathtools' colon relations (`\vcentcolon`, `\coloneqq`, ...; the
    /// non-legacy definitions).
    fn colon_family(&mut self, name: &str, out: &mut MList) {
        // \vcentcolon = \mathrel{\mathop\ordinarycolon}
        let vcent = || {
            Item::noad(
                NoadKind::Rel,
                Field::MList(vec![Item::noad(
                    NoadKind::Op(Limits::Normal),
                    Field::Char(mc(3, Fam::RM, 0x3A)),
                )]),
            )
        };
        let k = |n: i32| Item::noad(NoadKind::Rel, Field::MList(vec![Item::MuKern(Scaled(-n))]));
        let k12 = || k(65536 + folio_layout::scaled::round_decimals("2"));
        let dbl = |out: &mut MList| {
            out.push(vcent());
            out.push(k(folio_layout::scaled::round_decimals("9")));
            out.push(vcent());
        };
        let rel_char =
            |b: &Builder<'_>, c: char| Item::noad(NoadKind::Rel, Field::Char(b.syms.mathcode(c)));
        let rel_sym = |b: &Builder<'_>, n: &str| {
            b.sym(n).map_or_else(
                || Item::noad(NoadKind::Rel, Field::Empty),
                |m| Item::noad(NoadKind::Rel, Field::Char(m)),
            )
        };
        let (lead_dbl, colon_first) = (
            name.starts_with(char::is_uppercase),
            name.starts_with("colon")
                || name.starts_with("Colon")
                || name == "vcentcolon"
                || name == "dblcolon"
                || name.starts_with("coloneq")
                || name.starts_with("Coloneq"),
        );
        let colon = |out: &mut MList| {
            if lead_dbl {
                dbl(out);
            } else {
                out.push(vcent());
            }
        };
        let other = |b: &Builder<'_>| -> Item {
            let lower = name.to_lowercase();
            if lower.contains("approx") {
                rel_sym(b, "approx")
            } else if lower.contains("sim") {
                rel_sym(b, "sim")
            } else if lower.contains("dash") {
                rel_char(b, '-')
            } else {
                rel_char(b, '=')
            }
        };
        match name {
            "vcentcolon" => out.push(vcent()),
            "dblcolon" => dbl(out),
            _ if colon_first => {
                colon(out);
                out.push(k12());
                out.push(other(self));
            }
            _ => {
                out.push(other(self));
                out.push(k12());
                colon(out);
            }
        }
    }

    /// amsmath's `\ldots`/`\cdots` (`\mathinner{\ldotp\ldotp\ldotp}`), with
    /// the thin space `\extrap@` adds before punctuation.
    fn dots(&mut self, centered: bool, out: &mut MList) {
        // a package's one-glyph ellipsis (`\mathinner{\unicodeellipsis}`)
        let one = if centered { "@cdots" } else { "mathellipsis" };
        if let Some(crate::setup::Entry {
            def: Def::Sym(m),
            inner: true,
            ..
        }) = self.syms.package(one)
        {
            out.push(Item::noad(NoadKind::Inner, Field::Char(m)));
            return;
        }
        if let (true, Some(Def::Sym(m))) = (centered, self.syms.command("@cdots")) {
            self.push_char(m, out);
            return;
        }
        let dot = if centered { "cdotp" } else { "ldotp" };
        let mut l = MList::new();
        for _ in 0..3 {
            self.push_sym(dot, &mut l);
        }
        out.push(Item::noad(NoadKind::Inner, Field::MList(l)));
    }

    /// `\ddots` (fontmath.ltx).
    fn ddots(&mut self, out: &mut MList) {
        let f = self.fonts.text_fonts[0];
        let dot = |b: &Builder<'_>| b.text_char_box(f, b'.');
        let pt = Scaled::pt;
        let mut l = vec![Item::MuKern(mu(1))];
        // \raise7\p@\vbox{\kern7\p@\hbox{.}}
        let h = dot(self);
        let v = crate::engine::vpack_nat(vec![Node::kern(pt(7)), Node::HList(Arc::new(h))]);
        let mut v = v;
        v.shift = -pt(7);
        l.push(Item::noad(
            NoadKind::Ord,
            Field::Box(Node::VList(Arc::new(v))),
        ));
        l.push(Item::MuKern(mu(2)));
        let mut h = dot(self);
        h.shift = -pt(4);
        l.push(Item::noad(
            NoadKind::Ord,
            Field::Box(Node::HList(Arc::new(h))),
        ));
        l.push(Item::MuKern(mu(2)));
        let mut h = dot(self);
        h.shift = -pt(1);
        l.push(Item::noad(
            NoadKind::Ord,
            Field::Box(Node::HList(Arc::new(h))),
        ));
        l.push(Item::MuKern(mu(1)));
        out.push(Item::noad(NoadKind::Inner, Field::MList(l)));
    }

    /// `\hbox{c}` in font `f`.
    pub(crate) fn text_char_box(&self, f: folio_layout::FontId, c: u8) -> folio_layout::BoxNode {
        let font = self.store.get(f);
        let m = font.char(u16::from(c)).copied();
        let g = folio_layout::Glyph {
            font: f,
            ch: u16::from(c),
            width: m.map_or(Scaled::ZERO, |m| m.width),
            height: m.map_or(Scaled::ZERO, |m| m.height),
            depth: m.map_or(Scaled::ZERO, |m| m.depth),
        };
        crate::engine::hpack_nat(vec![Node::Glyph(g)])
    }

    /// The letters of an operator name in `\operator@font` (family 0).
    fn word(&mut self, s: &str) -> MList {
        let save = self.fam;
        self.fam = Some(Fam::RM);
        let mut l = MList::new();
        for ch in s.chars() {
            if ch == ' ' {
                // \, in \liminf etc.
                l.push(Item::MuGlue(self.params.thin_mu_skip));
                continue;
            }
            let m = self.syms.mathcode(ch);
            self.push_char(m, &mut l);
        }
        self.fam = save;
        l
    }

    /// amsopn's `\qopname`: `\mathop{\kern\z@\operator@font#3}` with
    /// `\nolimits` (`o`) or `\displaylimits` (`m`).
    fn operator(&mut self, text: &str, limits: Limits, out: &mut MList) {
        let mut l = MList::new();
        if self.amsmath {
            l.push(Item::Node(Node::kern(Scaled::ZERO)));
        }
        l.extend(self.word(text));
        out.push(Item::noad(NoadKind::Op(limits), Field::MList(l)));
    }

    // ---- commands --------------------------------------------------------------

    /// If `id` is a generalized fraction command, its parameters.
    fn frac_cmd(&self, id: NodeId) -> Option<FracCmd> {
        let name = self.ast.command_name(id)?;
        let d = |s: &str| self.syms.delimiter(s);
        let z = FracRule::Zero;
        Some(match name {
            "over" => FracCmd {
                thickness: FracRule::Default,
                left: None,
                right: None,
            },
            "atop" => FracCmd {
                thickness: z,
                left: None,
                right: None,
            },
            "above" => FracCmd {
                thickness: FracRule::Read,
                left: None,
                right: None,
            },
            "choose" => FracCmd {
                thickness: z,
                left: d("("),
                right: d(")"),
            },
            "brack" => FracCmd {
                thickness: z,
                left: d("["),
                right: d("]"),
            },
            "brace" => FracCmd {
                thickness: z,
                left: d("\\lbrace"),
                right: d("\\rbrace"),
            },
            _ => return None,
        })
    }

    /// A command node at `ids[i]`.
    #[allow(clippy::too_many_lines)] // a dispatch table
    fn command(
        &mut self,
        name: &str,
        c: &Command,
        ids: &[NodeId],
        i: usize,
        out: &mut MList,
    ) -> usize {
        let ams = self.amsmath;
        // a math font package's own definition wins over the builder's
        // composite and special definitions (newtxmath's `\neq`, `\widehat`)
        if let Some(e) = self.syms.package(name) {
            if let (true, Def::Sym(m)) = (e.inner, e.def) {
                out.push(Item::noad(
                    NoadKind::Inner,
                    Field::Char(m.with_fam(self.fam)),
                ));
            } else {
                self.symbol_def(name, Some(e.def), e.limits, c, out);
            }
            return i + 1;
        }
        match name {
            "ldots" | "dots" | "dotsc" | "dotso" | "hdots" | "mathellipsis" | "cdots" | "dotsb"
            | "dotsm" | "dotsi" => self.dots_cmd(name, ids, i, out),
            // ---- fractions (amsmath.sty §§ \frac, \genfrac) ----
            "cfrac" => {
                // {\displaystyle\frac{\strut\ifx r#1\hfill\fi#2\ifx l#1\hfill\fi}{#3}}
                // \kern-\nulldelimiterspace
                let pos = c
                    .args
                    .iter()
                    .find(|a| matches!(a.shape, folio_syntax::ast::ArgShape::Bracket))
                    .and_then(|a| a.nodes())
                    .and_then(|n| self.ast.plain_text(n))
                    .unwrap_or_default();
                let n = c
                    .args
                    .iter()
                    .filter(|a| matches!(a.shape, folio_syntax::ast::ArgShape::Brace))
                    .count();
                let (a1, a2) = if n >= 2 {
                    (self.brace_arg(c, n - 2), self.brace_arg(c, n - 1))
                } else {
                    (Vec::new(), self.brace_arg(c, 0))
                };
                let strut = BoxNodeLike::strut(self.params);
                let mut num = vec![Item::noad(NoadKind::Ord, Field::Box(strut))];
                if pos.trim() == "r" {
                    num.push(Item::Node(Node::glue(Glue::fill())));
                }
                num.extend(self.list(&a1));
                if pos.trim() == "l" {
                    num.push(Item::Node(Node::glue(Glue::fill())));
                }
                let den = self.list(&a2);
                let f = self.genfrac(None, None, DelimCode::NULL, DelimCode::NULL, num, den, true);
                out.push(Item::noad(
                    NoadKind::Ord,
                    Field::MList(vec![Item::Style(StyleCode::D), f]),
                ));
                out.push(Item::Node(Node::kern(-self.params.null_delimiter_space)));
            }
            "frac" | "dfrac" | "tfrac" | "binom" | "dbinom" | "tbinom" => {
                let (style, thick, delims) = match name {
                    "frac" => (None, None, false),
                    "dfrac" => (Some(StyleCode::D), None, false),
                    "tfrac" => (Some(StyleCode::T), None, false),
                    "binom" => (None, Some(Scaled::ZERO), true),
                    "dbinom" => (Some(StyleCode::D), Some(Scaled::ZERO), true),
                    _ => (Some(StyleCode::T), Some(Scaled::ZERO), true),
                };
                let (l, r) = if delims {
                    (self.delim("("), self.delim(")"))
                } else {
                    (DelimCode::NULL, DelimCode::NULL)
                };
                let num = self.list(self.marg(c, 0));
                let den = self.list(self.marg(c, 1));
                let f = self.genfrac(style, thick, l, r, num, den, name == "frac");
                out.push(f);
            }
            "genfrac" => {
                // the signature may declare fewer than six arguments: read the
                // rest from the following items, as TeX would
                let mut args: Vec<Vec<NodeId>> = c
                    .args
                    .iter()
                    .filter_map(|a| a.nodes().map(<[NodeId]>::to_vec))
                    .collect();
                let mut next = i + 1;
                while args.len() < 6 && next < ids.len() {
                    match self.ast.kind(ids[next]) {
                        NodeKind::Space | NodeKind::Comment(_) => {}
                        NodeKind::Group(g) => args.push(g.clone()),
                        _ => args.push(vec![ids[next]]),
                    }
                    next += 1;
                }
                args.resize(6, Vec::new());
                let text = |b: &Builder<'_>, n: &[NodeId]| {
                    let t = b.delim_text(n);
                    if n.is_empty() {
                        String::new()
                    } else {
                        t
                    }
                };
                let ld = text(self, &args[0]);
                let rd = text(self, &args[1]);
                let l = if ld.trim().is_empty() {
                    DelimCode::NULL
                } else {
                    self.delim(&ld)
                };
                let r = if rd.trim().is_empty() {
                    DelimCode::NULL
                } else {
                    self.delim(&rd)
                };
                let th = self.ast.plain_text(&args[2]).unwrap_or_default();
                let thick = if th.trim().is_empty() {
                    None
                } else {
                    Some(self.parse_dimen_str(&th, false).unwrap_or_default())
                };
                let st = self.ast.plain_text(&args[3]).unwrap_or_default();
                let style = match st.trim() {
                    "0" => Some(StyleCode::D),
                    "1" => Some(StyleCode::T),
                    "2" => Some(StyleCode::S),
                    "3" => Some(StyleCode::SS),
                    _ => None,
                };
                let num = self.list(&args[4]);
                let den = self.list(&args[5]);
                let f = self.genfrac(style, thick, l, r, num, den, false);
                out.push(f);
                return next;
            }
            "substack" => {
                // \subarray{c}#1\endsubarray: the argument is an alignment body
                // (`@alignarg`), a single `Rows` node whose rows split at \\
                let arg = self.marg(c, 0);
                let mut rows = self.rows_of(arg);
                if rows.is_empty() {
                    rows.push(vec![arg.to_vec()]);
                }
                let spec = ArraySpec {
                    kind: ArrayKind::Sub,
                    cols: vec![ColAlign::Center],
                    seps: vec![ColSep::Default; 2],
                    rows: self.cells(&rows, StyleCode::S),
                    row_skip: Vec::new(),
                    stretch: 65536,
                    pos: b'c',
                    vrules: Vec::new(),
                    hlines: Vec::new(),
                };
                out.push(Item::Deferred(Box::new(Deferred::Array(Box::new(spec)))));
            }
            // ---- radicals ----
            "sqrt" => {
                let index = c.args.iter().find(|a| {
                    matches!(a.shape, folio_syntax::ast::ArgShape::Bracket)
                        && matches!(a.value, ArgValue::Nodes(_))
                });
                let rad = self.marg_last(c);
                if let Some(ix) = index.and_then(|a| a.nodes()) {
                    let ix = ix.to_vec();
                    let index = self.list(&ix);
                    let radicand = self.list(&rad);
                    out.push(Item::Deferred(Box::new(Deferred::Root {
                        index,
                        radicand,
                        left: 0,
                        up: 0,
                    })));
                } else {
                    // txfonts' \@x@sqrt: \mkern3mu\hbox{$#1\sqrtsign{#2}$}
                    if let Some(k) = self.syms.setup.and_then(|s| s.sqrt_kern) {
                        out.push(Item::MuKern(k));
                    }
                    let f = self.group_field(&rad);
                    out.push(Item::noad(NoadKind::Radical(self.sqrt_delim()), f));
                }
            }
            "sqrtsign" => {
                let f = self.group_field(self.marg(c, 0));
                out.push(Item::noad(NoadKind::Radical(self.sqrt_delim()), f));
            }
            // ---- styles ----
            "displaystyle" => out.push(Item::Style(StyleCode::D)),
            "textstyle" => out.push(Item::Style(StyleCode::T)),
            "scriptstyle" => out.push(Item::Style(StyleCode::S)),
            "scriptscriptstyle" => out.push(Item::Style(StyleCode::SS)),
            "mathchoice" => {
                let l: Vec<MList> = (0..4).map(|k| self.list(self.marg(c, k))).collect();
                if let Ok(arr) = <[MList; 4]>::try_from(l) {
                    out.push(Item::Choice(Box::new(arr)));
                }
            }
            // ---- math alphabets ----
            "mathrm" | "mathbf" | "mathit" | "mathsf" | "mathtt" | "mathcal" | "mathnormal"
            | "mathbb" | "mathfrak" | "mathscr" | "Bbb" | "frak" | "bold" | "mathbbm" => {
                let fam = self.fonts.alphabet(name).unwrap_or(Fam::RM);
                let f = self.fam_field(self.marg(c, 0), fam);
                out.push(Item::noad(NoadKind::Ord, f));
            }
            // the old font switches: the family for the rest of the group (`{\bf x}`)
            "rm" | "bf" | "it" | "sf" | "tt" | "cal" | "mit" => {
                self.fam = Some(self.fonts.alphabet(name).unwrap_or(Fam::MI));
            }
            "ensuremath" => {
                let l = self.list(self.marg(c, 0));
                out.extend(l);
            }
            "boldsymbol" | "bm" => {
                let l = self.list(self.marg(c, 0));
                let kind = binrel_class(&l);
                out.push(deferred(kind, Deferred::Bold(l)));
            }
            "pmb" => {
                let l = self.list(self.marg(c, 0));
                let kind = binrel_class(&l);
                out.push(deferred(kind, Deferred::Pmb(l)));
            }
            "strut" => out.push(Item::noad(
                NoadKind::Ord,
                Field::Box(BoxNodeLike::strut(self.params)),
            )),
            "operatorname" | "operatornamewithlimits" => {
                let star = Self::has_star(c) || name == "operatornamewithlimits";
                let arg = self.marg(c, 0);
                let save = (self.fam, self.opname);
                self.fam = Some(Fam::RM);
                self.opname = true;
                let mut l = vec![Item::Node(Node::kern(Scaled::ZERO))];
                l.extend(self.list(arg));
                (self.fam, self.opname) = save;
                let lim = if star {
                    Limits::Normal
                } else {
                    Limits::NoLimits
                };
                out.push(Item::noad(NoadKind::Op(lim), Field::MList(l)));
            }
            // ---- atoms ----
            "mathop" | "mathbin" | "mathrel" | "mathopen" | "mathclose" | "mathpunct"
            | "mathord" | "mathinner" => {
                let kind = match name {
                    "mathop" => NoadKind::Op(Limits::Normal),
                    "mathbin" => NoadKind::Bin,
                    "mathrel" => NoadKind::Rel,
                    "mathopen" => NoadKind::Open,
                    "mathclose" => NoadKind::Close,
                    "mathpunct" => NoadKind::Punct,
                    "mathord" => NoadKind::Ord,
                    _ => NoadKind::Inner,
                };
                let f = self.group_field(self.marg(c, 0));
                out.push(Item::noad(kind, f));
            }
            "limits" | "nolimits" | "displaylimits" => {
                if let Some(Item::Noad(n)) = out.last_mut() {
                    if let NoadKind::Op(_) = n.kind {
                        n.kind = NoadKind::Op(match name {
                            "limits" => Limits::Limits,
                            "nolimits" => Limits::NoLimits,
                            _ => Limits::Normal,
                        });
                    }
                }
            }
            // ---- accents and over/under ----
            "overline" => {
                let f = self.group_field(self.marg(c, 0));
                out.push(Item::noad(NoadKind::Over, f));
            }
            "underline" => {
                let f = self.group_field(self.marg(c, 0));
                out.push(Item::noad(NoadKind::Under, f));
            }
            "widehat" | "widetilde" if self.syms.ams => {
                let (small, large) = if name == "widehat" {
                    (mc(0, Fam::EX, 0x62), mc(0, Fam::MSB, 0x5B))
                } else {
                    (mc(0, Fam::EX, 0x65), mc(0, Fam::MSB, 0x5D))
                };
                let content = self.group_field(self.marg(c, 0));
                out.push(Item::noad(NoadKind::WideAccent { small, large }, content));
            }
            "overrightarrow"
            | "overleftarrow"
            | "overleftrightarrow"
            | "underrightarrow"
            | "underleftarrow"
            | "underleftrightarrow"
                if ams =>
            {
                let fill = if name.ends_with("leftrightarrow") {
                    Fill::LeftRight
                } else if name.ends_with("leftarrow") {
                    Fill::Left
                } else {
                    Fill::Right
                };
                let content = self.list(self.marg(c, 0));
                out.push(deferred(
                    NoadKind::Ord,
                    Deferred::OverArrow {
                        content,
                        fill,
                        under: name.starts_with("under"),
                    },
                ));
            }
            "xrightarrow" | "xleftarrow" | "xleftrightarrow" | "xRightarrow" | "xLeftarrow"
            | "xLeftrightarrow" | "xmapsto" => {
                let below = c
                    .args
                    .iter()
                    .find(|a| matches!(a.shape, folio_syntax::ast::ArgShape::Bracket))
                    .and_then(|a| a.nodes())
                    .map(<[NodeId]>::to_vec)
                    .unwrap_or_default();
                let above = self.marg_last(c);
                let (fill, mu) = match name {
                    "xleftarrow" => (Fill::Left, [3, 0, 9, 5]),
                    "xleftrightarrow" => (Fill::LeftRight, [3, 3, 9, 9]),
                    "xRightarrow" => (Fill::DoubleRight, [0, 3, 5, 9]),
                    "xLeftarrow" => (Fill::DoubleLeft, [3, 0, 9, 5]),
                    "xLeftrightarrow" => (Fill::DoubleLeftRight, [3, 3, 9, 9]),
                    _ => (Fill::Right, [0, 3, 5, 9]),
                };
                let above = self.list(&above);
                let below = self.list(&below);
                out.push(deferred(
                    NoadKind::Rel,
                    Deferred::XArrow {
                        fill,
                        above,
                        below,
                        mu,
                    },
                ));
            }
            "sideset" => {
                // \sideset{pre}{post}\op; scripts after it attach to the result and are
                // handled by `scripts`
                let item = self.sideset_item(c, None);
                out.push(item);
            }
            "dddot" | "ddddot" => {
                let content = self.list(self.marg(c, 0));
                out.push(deferred(
                    NoadKind::Ord,
                    Deferred::Dots {
                        content,
                        n: if name == "dddot" { 3 } else { 4 },
                    },
                ));
            }
            "overbrace" | "underbrace" => {
                let l = self.list(self.marg(c, 0));
                let b = Item::Deferred(Box::new(Deferred::Brace {
                    content: l,
                    over: name == "overbrace",
                }));
                out.push(Item::noad(
                    NoadKind::Op(Limits::Limits),
                    Field::MList(vec![b]),
                ));
            }
            "nicefrac" => {
                // nicefrac in math: the numerator raised, a slash, the denominator lowered,
                // both in script style (as scripts of empty atoms, SPEC §5.8)
                let n = c
                    .args
                    .iter()
                    .filter(|a| matches!(a.value, ArgValue::Nodes(_)))
                    .count();
                let num = self.list(self.marg(c, n.saturating_sub(2)));
                let den = self.list(self.marg(c, n.saturating_sub(1)));
                let mut a = Noad::new(NoadKind::Ord, Field::Empty);
                a.sup = simplify(num);
                out.push(Item::Noad(Box::new(a)));
                self.char_item('/', out);
                let mut b = Noad::new(NoadKind::Ord, Field::Empty);
                b.sub = simplify(den);
                out.push(Item::Noad(Box::new(b)));
            }
            "overset" | "underset" | "stackrel" => {
                let top = self.list(self.marg(c, 0));
                let base = self.list(self.marg(c, 1));
                let kind = if name == "stackrel" {
                    NoadKind::Rel
                } else {
                    binrel_class(&base)
                };
                let mut nuc = MList::new();
                if name != "stackrel" {
                    nuc.push(Item::Node(Node::kern(Scaled::ZERO)));
                }
                nuc.extend(base);
                let mut op = Noad::new(NoadKind::Op(Limits::Limits), simplify_keep(nuc));
                if name == "underset" {
                    op.sub = simplify(top);
                } else {
                    op.sup = simplify(top);
                }
                out.push(Item::noad(
                    kind,
                    Field::MList(vec![Item::Noad(Box::new(op))]),
                ));
            }
            // ---- delimiters ----
            "big" | "Big" | "bigg" | "Bigg" | "bigl" | "Bigl" | "biggl" | "Biggl" | "bigr"
            | "Bigr" | "biggr" | "Biggr" | "bigm" | "Bigm" | "biggm" | "Biggm" => {
                let text = self.delim_text(self.marg(c, 0));
                let d = self.delim(&text);
                let base = name.trim_end_matches(['l', 'r', 'm']);
                let size = if ams {
                    match base {
                        "big" => 65536,
                        "Big" => 98304,
                        "bigg" => 131_072,
                        _ => 163_840,
                    }
                } else {
                    match base {
                        "big" => -(Scaled::pt(8).0 + 32768),
                        "Big" => -(Scaled::pt(11).0 + 32768),
                        "bigg" => -(Scaled::pt(14).0 + 32768),
                        _ => -(Scaled::pt(17).0 + 32768),
                    }
                };
                let kind = match name.as_bytes().last() {
                    Some(b'l') => NoadKind::Open,
                    Some(b'r') => NoadKind::Close,
                    Some(b'm') => NoadKind::Rel,
                    _ => NoadKind::Ord,
                };
                out.push(deferred(
                    kind,
                    Deferred::Big {
                        delim: d,
                        size,
                        kind: NoadKind::Ord,
                    },
                ));
            }
            // ---- spacing ----
            "," | "thinspace" => out.push(Item::MuGlue(self.params.thin_mu_skip)),
            ":" | ">" | "medspace" => out.push(Item::MuGlue(self.params.med_mu_skip)),
            ";" | "thickspace" => out.push(Item::MuGlue(self.params.thick_mu_skip)),
            "!" | "negthinspace" => out.push(Item::MuGlue(neg(self.params.thin_mu_skip))),
            "negmedspace" => out.push(Item::MuGlue(neg(self.params.med_mu_skip))),
            "negthickspace" => out.push(Item::MuGlue(neg(self.params.thick_mu_skip))),
            "quad" => out.push(Item::Node(Node::glue(Glue::fixed(self.text_quad())))),
            // `\and` only means something in math as mathpartir's rule separator (D-083)
            "qquad" | "and" => out.push(Item::Node(Node::glue(Glue::fixed(
                self.text_quad().mul_int(2),
            )))),
            "enspace" => out.push(Item::Node(Node::kern(Scaled(self.text_quad().0 / 2)))),
            "enskip" => out.push(Item::Node(Node::glue(Glue::fixed(Scaled(
                self.text_quad().0 / 2,
            ))))),
            " " | "space" => out.push(Item::Node(Node::glue(self.text_space()))),
            "nobreakspace" => {
                out.push(Item::Node(Node::Penalty(10000)));
                out.push(Item::Node(Node::glue(self.text_space())));
            }
            // `\vspace` in a display is LaTeX's `\vadjust{\vskip ..}`, not part of the
            // formula; it is dropped (D-037). amsthm's `\qedhere`: the QED mark stays at
            // the end of the proof (D-041)
            "/" | "@" | "-" | "relax" | "protect" | "nolinebreak" | "m@th"
            | "allowdisplaybreaks" | "displaybreak" | "boldmath" | "unboldmath" | "normalfont"
            | "vspace" | "qedhere" | "xspace" | "noalign"
            // xy-pic's declarations in a formula print nothing (SPEC §5.8)
            | "uppercurveobject" | "lowercurveobject" | "twocellhead" | "twocelltail"
            | "entrymodifiers" | "SelectTips" | "UseAllTwocells" | "UseTwocells" => {}
            "nobreak" => out.push(Item::Node(Node::Penalty(10000))),
            "allowbreak" => out.push(Item::Node(Node::Penalty(0))),
            "nonscript" => out.push(Item::NonScript),
            "kern" | "hskip" | "mkern" | "mskip" => {
                let mu_ok = name.starts_with('m');
                let (d, g, n) = self.scan_glue_nodes(&ids[i + 1..], mu_ok);
                let Some(d) = d else {
                    self.warnings
                        .push(MathWarning::BadDimension(format!("\\{name}")));
                    return i + 1;
                };
                let item = match name {
                    "kern" => Item::Node(Node::kern(d)),
                    "mkern" => Item::MuKern(d),
                    "mskip" => Item::MuGlue(g.unwrap_or(Glue::fixed(d))),
                    _ => Item::Node(Node::glue(g.unwrap_or(Glue::fixed(d)))),
                };
                out.push(item);
                return i + 1 + n;
            }
            "hspace" | "mspace" => {
                let t = self.ast.plain_text(self.marg(c, 0)).unwrap_or_default();
                let mu_ok = name == "mspace";
                match self.parse_glue_str(&t, mu_ok) {
                    Some(g) if mu_ok => out.push(Item::MuGlue(g)),
                    Some(g) => out.push(Item::Node(Node::glue(g))),
                    None => self
                        .warnings
                        .push(MathWarning::BadDimension(format!("\\{name}{{{t}}}"))),
                }
            }
            "hfill" => out.push(Item::Node(Node::glue(Glue::fill()))),
            "hfil" => out.push(Item::Node(Node::glue(Glue::fil()))),
            "hss" => out.push(Item::Node(Node::glue(MathParams::ss_glue()))),
            // ---- phantoms and smash ----
            "phantom" | "hphantom" | "vphantom" => {
                let content = self.list(self.marg(c, 0));
                out.push(deferred(
                    NoadKind::Ord,
                    Deferred::Phantom {
                        content,
                        h: name != "vphantom",
                        v: name != "hphantom",
                    },
                ));
            }
            "smash" => {
                let opt = c
                    .args
                    .iter()
                    .find(|a| matches!(a.shape, folio_syntax::ast::ArgShape::Bracket))
                    .and_then(|a| a.nodes())
                    .and_then(|n| self.ast.plain_text(n));
                let (top, bot) = match opt.as_deref().map(str::trim) {
                    Some("t") => (true, false),
                    Some("b") => (false, true),
                    _ => (true, true),
                };
                let content = self.list(&self.marg_last(c));
                out.push(deferred(
                    NoadKind::Ord,
                    Deferred::Smash { content, top, bot },
                ));
            }
            "mathllap" | "mathrlap" | "mathclap" | "clap" | "llap" | "rlap" => {
                let content = self.list(&self.marg_last(c));
                let align = match name {
                    "mathllap" | "llap" => 0,
                    "mathclap" | "clap" => 1,
                    _ => 2,
                };
                out.push(deferred(NoadKind::Ord, Deferred::Lap { content, align }));
            }
            "boxed" => {
                let l = self.list(self.marg(c, 0));
                out.push(deferred(NoadKind::Ord, Deferred::Boxed(l)));
            }
            // ---- text ----
            "text" | "textnormal" | "textrm" | "textbf" | "textit" | "textsf" | "texttt"
            | "textsl" | "textsc" | "textup" | "textmd" | "emph" | "intertext" => {
                if name == "text" {
                    let nodes = self.marg(c, 0).to_vec();
                    out.push(Item::noad(
                        NoadKind::Ord,
                        Field::MList(vec![Item::Text {
                            nodes,
                            scaled: true,
                        }]),
                    ));
                } else {
                    out.push(Item::noad(
                        NoadKind::Ord,
                        Field::MList(vec![Item::Text {
                            nodes: vec![ids[i]],
                            scaled: self.amsmath,
                        }]),
                    ));
                }
            }
            "vcenter" => {
                // `\vcenter{..}` (TeX §1167): its material as text, centred on the axis
                let nodes = self.marg(c, 0).to_vec();
                out.push(Item::noad(
                    NoadKind::Vcenter,
                    Field::MList(vec![Item::Text {
                        nodes,
                        scaled: false,
                    }]),
                ));
            }
            "mbox" | "hbox" | "makebox" | "fbox" | "framebox" | "raisebox" | "parbox" | "rule"
            | "resizebox" | "scalebox" | "rotatebox" | "colorbox" | "fcolorbox" | "xymatrix" => {
                // \mbox and the other text-mode boxes: an hbox at the text size
                out.push(Item::noad(
                    NoadKind::Ord,
                    Field::MList(vec![Item::Text {
                        nodes: vec![ids[i]],
                        scaled: false,
                    }]),
                ));
            }
            // ---- tags and labels (displays) ----
            "tag" => {
                self.tag.tag = Some(self.marg(c, 0).to_vec());
                self.tag.star = Self::has_star(c);
            }
            "notag" | "nonumber" => self.tag.notag = true,
            "label" => {
                if let Some(t) = self.ast.plain_text(self.marg(c, 0)) {
                    self.tag.labels.push(t);
                }
            }
            // ---- operators with a word ----
            "pmod" | "pod" | "mod" => self.mod_cmd(name, c, out),
            // ---- symbol commands without signature ----
            _ => {
                if self.composite(name, out) {
                    return i + 1;
                }
                let def = self.syms.command(name);
                self.symbol_def(name, def, None, c, out);
            }
        }
        i + 1
    }

    /// A symbol command with its definition `def` (an accent or radical takes
    /// `c`'s argument; `limits` is the convention of an operator reached
    /// through amsmath's `\slimits@`/`\ilimits@`).
    fn symbol_def(
        &mut self,
        name: &str,
        def: Option<Def>,
        limits: Option<Limits>,
        c: &Command,
        out: &mut MList,
    ) {
        match def {
            Some(Def::Sym(m)) if m.class == 1 && limits.is_some() => {
                out.push(Item::noad(
                    NoadKind::Op(limits.unwrap_or_default()),
                    Field::Char(m.with_fam(self.fam)),
                ));
            }
            Some(Def::Accent(a)) => {
                let a = a.with_fam(self.fam);
                if let Some((codes, nucleus)) = self.accent_chain(a, self.marg(c, 0)) {
                    // amsmath's \macc@nested: accents over accents
                    let nucleus = self.list(&nucleus);
                    out.push(Item::Deferred(Box::new(Deferred::NestedAccent {
                        codes,
                        nucleus,
                    })));
                } else {
                    let f = self.group_field(self.marg(c, 0));
                    out.push(Item::noad(NoadKind::Accent(a), f));
                }
            }
            Some(Def::Radical(d)) => {
                let f = self.group_field(self.marg(c, 0));
                out.push(Item::noad(NoadKind::Radical(d), f));
            }
            Some(Def::Sym(m)) => self.push_char(m, out),
            Some(Def::Delim(d)) => self.push_char(d.as_char(), out),
            None => {
                if let Some((w, l)) = operator_name(name) {
                    self.operator(w, l, out);
                } else {
                    self.unknown(name, c, out);
                }
            }
        }
    }

    /// If `arg` is itself a single accent command (amsmath counts nested
    /// `\mathaccentV`s), the chain of accent codes (outermost first) and the
    /// innermost nucleus.
    fn accent_chain(
        &self,
        outer: MathChar,
        arg: &[NodeId],
    ) -> Option<(Vec<MathChar>, Vec<NodeId>)> {
        if !self.amsmath {
            return None;
        }
        let mut codes = vec![outer];
        let mut cur: Vec<NodeId> = arg.to_vec();
        loop {
            let real: Vec<NodeId> = cur
                .iter()
                .copied()
                .filter(|&n| !matches!(self.ast.kind(n), NodeKind::Space | NodeKind::Comment(_)))
                .collect();
            let [one] = real.as_slice() else { break };
            let inner = match self.ast.kind(*one) {
                NodeKind::Group(g) => g.clone(),
                _ => vec![*one],
            };
            let [only] = inner.as_slice() else { break };
            let NodeKind::Command(c) = self.ast.kind(*only) else {
                break;
            };
            let name = self.ast.str(c.name);
            let Some(Def::Accent(a)) = self.syms.command(name) else {
                break;
            };
            codes.push(a.with_fam(self.fam));
            cur = c
                .args
                .iter()
                .find_map(|x| x.nodes())
                .map(<[NodeId]>::to_vec)
                .unwrap_or_default();
        }
        (codes.len() > 1).then_some((codes, cur))
    }

    /// The `n`-th braced argument.
    fn brace_arg(&self, c: &Command, n: usize) -> Vec<NodeId> {
        c.args
            .iter()
            .filter(|a| matches!(a.shape, folio_syntax::ast::ArgShape::Brace))
            .nth(n)
            .and_then(|a| a.nodes())
            .map(<[NodeId]>::to_vec)
            .unwrap_or_default()
    }

    /// The last argument holding nodes.
    fn marg_last(&self, c: &Command) -> Vec<NodeId> {
        c.args
            .iter()
            .rev()
            .find(|a| matches!(a.value, ArgValue::Nodes(_)))
            .and_then(|a| a.nodes())
            .map(<[NodeId]>::to_vec)
            .unwrap_or_default()
    }

    /// Greedy rendering of an unknown command (§3.3, D-007): its arguments
    /// as groups.
    fn unknown(&mut self, name: &str, c: &Command, out: &mut MList) {
        // beamer's overlay commands in a formula (SPEC §5.10.2): the material, shown on
        // every slide (`\alt`: the first branch, `\temporal`: the middle one)
        let pick = match name {
            "only" | "uncover" | "visible" | "onslide" | "alert" | "structure" | "alt" => Some(0),
            "temporal" => Some(1),
            _ => None,
        };
        if let Some(k) = pick {
            let braces: Vec<&[NodeId]> = c
                .args
                .iter()
                .filter(|a| matches!(a.shape, folio_syntax::ast::ArgShape::Brace))
                .filter_map(|a| a.nodes())
                .collect();
            if let Some(n) = braces.get(k) {
                let n = n.to_vec();
                let it = self.group_item(&n);
                out.push(it);
            }
            return;
        }
        if name == "invisible" {
            let content = self.list(&self.marg_last(c));
            out.push(deferred(
                NoadKind::Ord,
                Deferred::Phantom {
                    content,
                    h: true,
                    v: true,
                },
            ));
            return;
        }
        self.warnings
            .push(MathWarning::UnknownCommand(format!("\\{name}")));
        for a in &c.args {
            if let ArgValue::Nodes(n) = &a.value {
                if !n.is_empty() {
                    let n = n.clone();
                    let it = self.group_item(&n);
                    out.push(it);
                }
            }
        }
    }

    /// The source text of a delimiter argument (`\big(`, `\big\langle`).
    fn delim_text(&self, ids: &[NodeId]) -> String {
        let Some(&id) = ids.first() else {
            return ".".into();
        };
        match self.ast.kind(id) {
            NodeKind::MathChar { ch, .. } => ch.to_string(),
            NodeKind::MathSymbol { name, .. } => format!("\\{}", self.ast.str(*name)),
            NodeKind::Command(c) => format!("\\{}", self.ast.str(c.name)),
            NodeKind::Text(t) => self.ast.str(*t).chars().take(1).collect(),
            NodeKind::Group(g) => self.delim_text(g),
            _ => ".".into(),
        }
    }

    /// amsmath's `\genfrac` (pdflatex branch):
    /// `{#1{\begingroup#4\endgroup\@@above..#3\relax#5}}`; `\frac` is
    /// `{\begingroup#1\endgroup\@@over#2}`.
    #[allow(clippy::too_many_arguments)]
    fn genfrac(
        &self,
        style: Option<StyleCode>,
        thickness: Option<Scaled>,
        left: DelimCode,
        right: DelimCode,
        num: MList,
        den: MList,
        plain_frac: bool,
    ) -> Item {
        let f = Item::noad(
            NoadKind::Fraction(Box::new(Fraction {
                thickness,
                num: Field::MList(num),
                denom: Field::MList(den),
                left,
                right,
            })),
            Field::Empty,
        );
        let inner = Item::noad(NoadKind::Ord, Field::MList(vec![f]));
        if plain_frac {
            return inner;
        }
        match style {
            // {\relax{..}}: the inner ord is simplified away
            None => inner,
            Some(s) => Item::noad(NoadKind::Ord, Field::MList(vec![Item::Style(s), inner])),
        }
    }

    /// amsmath's `\pmod`, `\pod`, `\mod`.
    fn mod_cmd(&mut self, name: &str, c: &Command, out: &mut MList) {
        let arg = self.list(self.marg(c, 0));
        out.push(Item::Node(Node::Penalty(0))); // \allowbreak
        let big = if self.display { mu(18) } else { mu(0) };
        if name == "mod" {
            {
                // \if@display\mkern18mu\else\mkern12mu\fi{\operator@font mod}\,\,#1
                out.push(Item::MuKern(if self.display { big } else { mu(12) }));
                let w = self.word("mod");
                out.push(Item::noad(NoadKind::Ord, Field::MList(w)));
                out.push(Item::MuGlue(self.params.thin_mu_skip));
                out.push(Item::MuGlue(self.params.thin_mu_skip));
                out.extend(arg);
            }
        } else {
            {
                // \pod: \if@display\mkern18mu\else\mkern8mu\fi(#1);
                // \pmod: \pod{{\operator@font mod}\mkern6mu#1}
                out.push(Item::MuKern(if self.display { big } else { mu(8) }));
                let lp = self.syms.mathcode('(');
                let rp = self.syms.mathcode(')');
                self.push_char(lp, out);
                if name == "pmod" {
                    let w = self.word("mod");
                    out.push(Item::noad(NoadKind::Ord, simplify(w)));
                    out.push(Item::MuKern(mu(6)));
                }
                out.extend(arg);
                self.push_char(rp, out);
            }
        }
    }

    // ---- environments ----------------------------------------------------------

    fn environment(&mut self, name: &str, e: &folio_syntax::ast::Environment, out: &mut MList) {
        let rows = self.rows_of(&e.body);
        let (left, right) = match name {
            "pmatrix" | "pmatrix*" => ("(", ")"),
            "bmatrix" | "bmatrix*" => ("[", "]"),
            "Bmatrix" | "Bmatrix*" => ("\\lbrace", "\\rbrace"),
            "vmatrix" | "vmatrix*" => ("|", "|"),
            "Vmatrix" | "Vmatrix*" => ("\\Vert", "\\Vert"),
            _ => ("", ""),
        };
        match name {
            "matrix" | "pmatrix" | "bmatrix" | "Bmatrix" | "vmatrix" | "Vmatrix" | "matrix*"
            | "pmatrix*" | "bmatrix*" | "Bmatrix*" | "vmatrix*" | "Vmatrix*" => {
                let ncols = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
                let spec = ArraySpec {
                    kind: ArrayKind::Array,
                    cols: vec![ColAlign::Center; ncols],
                    seps: vec![ColSep::Default; ncols + 1],
                    rows: self.cells(&rows, StyleCode::T),
                    row_skip: self.row_skips(&e.body),
                    stretch: 65536,
                    pos: b'c',
                    vrules: Vec::new(),
                    hlines: Vec::new(),
                };
                let sep = self.params.array_col_sep;
                let mut l = vec![Item::Node(Node::glue(Glue::fixed(-sep)))];
                l.push(Item::Deferred(Box::new(Deferred::Array(Box::new(spec)))));
                l.push(Item::Node(Node::glue(Glue::fixed(-sep))));
                if left.is_empty() {
                    out.extend(l);
                } else {
                    let ld = self.delim(left);
                    let rd = self.delim(right);
                    let mut lr = vec![Item::noad(NoadKind::Left(ld), Field::Empty)];
                    lr.extend(l);
                    lr.push(Item::noad(
                        NoadKind::Right {
                            delim: rd,
                            middle: false,
                        },
                        Field::Empty,
                    ));
                    out.push(Item::noad(NoadKind::Inner, Field::MList(lr)));
                }
            }
            "smallmatrix" => {
                let ncols = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
                let spec = ArraySpec {
                    kind: ArrayKind::Small,
                    cols: vec![ColAlign::Center; ncols],
                    seps: vec![ColSep::Default; ncols + 1],
                    rows: self.cells(&rows, StyleCode::S),
                    row_skip: self.row_skips(&e.body),
                    stretch: 65536,
                    pos: b'c',
                    vrules: Vec::new(),
                    hlines: Vec::new(),
                };
                // \null\,\vcenter\bgroup .. \egroup\,
                out.push(Item::noad(
                    NoadKind::Ord,
                    Field::Box(Node::HList(Arc::default())),
                ));
                out.push(Item::MuGlue(self.params.thin_mu_skip));
                out.push(Item::Deferred(Box::new(Deferred::Array(Box::new(spec)))));
                out.push(Item::MuGlue(self.params.thin_mu_skip));
            }
            "cases" | "dcases" | "rcases" => {
                // \left\lbrace\def\arraystretch{1.2}\array{@{}l@{\quad}l@{}}
                let quad = Node::glue(Glue::fixed(self.text_quad()));
                let style = if name == "dcases" {
                    StyleCode::D
                } else {
                    StyleCode::T
                };
                let spec = ArraySpec {
                    kind: ArrayKind::Array,
                    cols: vec![ColAlign::Left, ColAlign::Left],
                    seps: vec![
                        ColSep::At(Vec::new()),
                        ColSep::At(vec![quad]),
                        ColSep::At(Vec::new()),
                    ],
                    rows: self.cells(&rows, style),
                    row_skip: self.row_skips(&e.body),
                    stretch: 78643, // 1.2
                    pos: b'c',
                    vrules: Vec::new(),
                    hlines: Vec::new(),
                };
                let (ld, rd) = if name == "rcases" {
                    (DelimCode::NULL, self.delim("\\rbrace"))
                } else {
                    (self.delim("\\lbrace"), DelimCode::NULL)
                };
                let lr = vec![
                    Item::noad(NoadKind::Left(ld), Field::Empty),
                    Item::Deferred(Box::new(Deferred::Array(Box::new(spec)))),
                    Item::noad(
                        NoadKind::Right {
                            delim: rd,
                            middle: false,
                        },
                        Field::Empty,
                    ),
                ];
                out.push(Item::noad(NoadKind::Inner, Field::MList(lr)));
            }
            "array" | "subarray" => {
                let spec_text = e
                    .args
                    .iter()
                    .rev()
                    .find_map(|a| a.nodes())
                    .and_then(|n| self.ast.plain_text(n))
                    .unwrap_or_else(|| "c".into());
                let pos = e
                    .args
                    .iter()
                    .find(|a| matches!(a.shape, folio_syntax::ast::ArgShape::Bracket))
                    .and_then(|a| a.nodes())
                    .and_then(|n| self.ast.plain_text(n))
                    .and_then(|s| s.trim().bytes().next())
                    .unwrap_or(b'c');
                let (cols, seps) = self.parse_colspec(&spec_text);
                let sub = name == "subarray";
                // array.sty: `|` rules and \hline (SPEC §5.6)
                let vrules = colspec_vrules(&spec_text);
                let (rows, hlines) = self.split_hlines(rows);
                let spec = ArraySpec {
                    kind: if sub {
                        ArrayKind::Sub
                    } else {
                        ArrayKind::Array
                    },
                    rows: self.cells(&rows, if sub { StyleCode::S } else { StyleCode::T }),
                    cols,
                    seps,
                    row_skip: self.row_skips(&e.body),
                    stretch: 65536,
                    pos,
                    vrules,
                    hlines,
                };
                out.push(Item::Deferred(Box::new(Deferred::Array(Box::new(spec)))));
            }
            "aligned" | "alignedat" | "split" | "gathered" => {
                let gathered = name == "gathered";
                let ncols = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
                let cols = (0..ncols)
                    .map(|k| {
                        if gathered {
                            ColAlign::Center
                        } else if k % 2 == 0 {
                            ColAlign::Right
                        } else {
                            ColAlign::Left
                        }
                    })
                    .collect();
                let mut cells = self.cells(&rows, StyleCode::D);
                if !gathered {
                    // the right column of each pair starts with {}: `$\displaystyle{{}##}$`
                    for row in &mut cells {
                        for (k, cell) in row.iter_mut().enumerate() {
                            if k % 2 == 1 {
                                let inner = std::mem::take(cell);
                                let mut l =
                                    vec![Item::noad(NoadKind::Ord, Field::MList(Vec::new()))];
                                l.extend(inner);
                                *cell = vec![Item::noad(NoadKind::Ord, simplify_keep(l))];
                            } else {
                                let inner = std::mem::take(cell);
                                *cell = vec![Item::noad(NoadKind::Ord, simplify_keep(inner))];
                            }
                        }
                    }
                }
                let pos = e
                    .args
                    .iter()
                    .find(|a| matches!(a.shape, folio_syntax::ast::ArgShape::Bracket))
                    .and_then(|a| a.nodes())
                    .and_then(|n| self.ast.plain_text(n))
                    .and_then(|s| s.trim().bytes().next())
                    .unwrap_or(b'c');
                let spec = ArraySpec {
                    kind: if gathered {
                        ArrayKind::Gathered
                    } else if name == "alignedat" {
                        ArrayKind::AlignedAt
                    } else {
                        ArrayKind::Aligned
                    },
                    cols,
                    seps: vec![ColSep::Default; ncols + 1],
                    rows: cells,
                    row_skip: self.row_skips(&e.body),
                    stretch: 65536,
                    pos,
                    vrules: Vec::new(),
                    hlines: Vec::new(),
                };
                // \alignedspace@left: \null (\null\, after a negative skip or kern)
                let neg_before = matches!(
                    out.last(),
                    Some(Item::Node(Node::Kern(k))) if k.width < Scaled::ZERO
                ) || matches!(
                    out.last(),
                    Some(Item::Node(Node::Glue(g))) if g.spec.width < Scaled::ZERO
                );
                out.push(Item::noad(
                    NoadKind::Ord,
                    Field::Box(Node::HList(Arc::default())),
                ));
                if neg_before {
                    out.push(Item::MuGlue(self.params.thin_mu_skip));
                }
                out.push(Item::Deferred(Box::new(Deferred::Array(Box::new(spec)))));
            }
            _ => {
                // other math environments inside a formula: typeset the body
                let body = e.body.clone();
                out.extend(self.list(&body));
            }
        }
    }

    /// The `split` environment's array (an `aligned`-like `\ialign` with
    /// `\strut@` in the left column), as a `\vcenter`.
    pub(crate) fn split_array(&mut self, body: &[NodeId], out: &mut MList) {
        let rows = self.rows_of(body);
        let ncols = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
        let mut cells = self.cells(&rows, StyleCode::D);
        for row in &mut cells {
            for (k, cell) in row.iter_mut().enumerate() {
                let inner = std::mem::take(cell);
                if k % 2 == 1 {
                    let mut l = vec![Item::noad(NoadKind::Ord, Field::MList(Vec::new()))];
                    l.extend(inner);
                    *cell = vec![Item::noad(NoadKind::Ord, simplify_keep(l))];
                } else {
                    *cell = vec![Item::noad(NoadKind::Ord, simplify_keep(inner))];
                }
            }
        }
        let spec = ArraySpec {
            kind: ArrayKind::AlignedAt,
            cols: (0..ncols)
                .map(|k| {
                    if k % 2 == 0 {
                        ColAlign::Right
                    } else {
                        ColAlign::Left
                    }
                })
                .collect(),
            seps: vec![ColSep::Default; ncols + 1],
            rows: cells,
            row_skip: self.row_skips(body),
            stretch: 65536,
            pos: b'c',
            vrules: Vec::new(),
            hlines: Vec::new(),
        };
        out.push(Item::Deferred(Box::new(Deferred::Array(Box::new(spec)))));
    }

    /// Rows of cells (node lists) of an alignment body.
    pub(crate) fn rows_of(&self, body: &[NodeId]) -> Vec<Vec<Vec<NodeId>>> {
        let mut rows = self.all_rows(body);
        // a trailing empty row after a final \\ is not a row (\crcr)
        if rows
            .last()
            .is_some_and(|r: &Vec<Vec<NodeId>>| r.len() <= 1 && r.iter().all(|c| self.blank(c)))
            && rows.len() > 1
        {
            rows.pop();
        }
        rows
    }

    /// Every row of an alignment body, a trailing empty one after a final `\\`
    /// included: amsmath's top-level displays (`align`, `gather`, `multline`, ..) and
    /// the kernel's `eqnarray` end with `\math@cr`/`\@@eqncr`, a `\cr` that sets
    /// the empty row (SPEC §5.6); inner alignments end with `\crcr` ([`Self::rows_of`]).
    pub(crate) fn all_rows(&self, body: &[NodeId]) -> Vec<Vec<Vec<NodeId>>> {
        let mut rows = Vec::new();
        for &b in body {
            if let NodeKind::Rows(rs) = self.ast.kind(b) {
                for &r in rs {
                    if let NodeKind::Row(row) = self.ast.kind(r) {
                        let cells: Vec<Vec<NodeId>> = row
                            .cells
                            .iter()
                            .map(|&c| match self.ast.kind(c) {
                                NodeKind::Cell(n) => n.clone(),
                                _ => vec![c],
                            })
                            .collect();
                        rows.push(cells);
                    }
                }
            }
        }
        rows
    }

    /// Takes the `\hline`s at the start of each row's first cell (array.sty's
    /// `\noalign{\hrule}`): the counts before each row and, last, after the last row (a
    /// final row holding only `\hline`s is not a row).
    fn split_hlines(&self, mut rows: Vec<Vec<Vec<NodeId>>>) -> (Vec<Vec<Vec<NodeId>>>, Vec<u8>) {
        let mut counts = Vec::with_capacity(rows.len() + 1);
        for row in &mut rows {
            let mut n = 0u8;
            if let Some(first) = row.first_mut() {
                let mut k = 0;
                while k < first.len() {
                    match self.ast.kind(first[k]) {
                        NodeKind::Space | NodeKind::Comment(_) => k += 1,
                        _ if self.ast.command_name(first[k]) == Some("hline") => {
                            n = n.saturating_add(1);
                            k += 1;
                        }
                        _ => break,
                    }
                }
                if n > 0 {
                    first.drain(..k);
                }
            }
            counts.push(n);
        }
        if rows.len() > 1
            && counts.last().is_some_and(|&n| n > 0)
            && rows
                .last()
                .is_some_and(|r| r.len() <= 1 && r.iter().all(|c| self.blank(c)))
        {
            rows.pop();
        } else {
            counts.push(0);
        }
        if counts.iter().all(|&n| n == 0) {
            counts.clear();
        }
        (rows, counts)
    }

    fn blank(&self, ids: &[NodeId]) -> bool {
        ids.iter().all(|&i| {
            matches!(
                self.ast.kind(i),
                NodeKind::Space | NodeKind::Comment(_) | NodeKind::ParBreak
            )
        })
    }

    /// The `\\[dim]` skips after each row.
    pub(crate) fn row_skips(&mut self, body: &[NodeId]) -> Vec<Scaled> {
        let mut out = Vec::new();
        for &b in body {
            if let NodeKind::Rows(rs) = self.ast.kind(b) {
                for &r in rs {
                    if let NodeKind::Row(row) = self.ast.kind(r) {
                        let mut skip = Scaled::ZERO;
                        if let Some(end) = row.end {
                            if let NodeKind::Command(c) = self.ast.kind(end) {
                                for a in &c.args {
                                    if let (folio_syntax::ast::ArgShape::Bracket, Some(n)) =
                                        (a.shape, a.nodes())
                                    {
                                        let t = self.ast.plain_text(n).unwrap_or_default();
                                        skip = self.parse_dimen_str(&t, false).unwrap_or_default();
                                    }
                                }
                            }
                        }
                        out.push(skip);
                    }
                }
            }
        }
        out
    }

    fn cells(&mut self, rows: &[Vec<Vec<NodeId>>], style: StyleCode) -> Vec<Vec<MList>> {
        rows.iter()
            .map(|r| {
                r.iter()
                    .map(|c| {
                        let mut l = vec![Item::Style(style)];
                        l.extend(self.list(c));
                        l
                    })
                    .collect()
            })
            .collect()
    }

    /// A LaTeX `array` column specification (`lcr`, `@{..}`, `|` ignored).
    fn parse_colspec(&mut self, s: &str) -> (Vec<ColAlign>, Vec<ColSep>) {
        let mut cols = Vec::new();
        let mut seps = vec![ColSep::Default];
        let b: Vec<char> = s.chars().collect();
        let mut k = 0;
        while k < b.len() {
            match b[k] {
                'l' | 'c' | 'r' => {
                    cols.push(match b[k] {
                        'l' => ColAlign::Left,
                        'c' => ColAlign::Center,
                        _ => ColAlign::Right,
                    });
                    seps.push(ColSep::Default);
                }
                '@' | '!' => {
                    // @{text}: only spacing commands are understood
                    let mut depth = 0;
                    let mut text = String::new();
                    k += 1;
                    while k < b.len() {
                        match b[k] {
                            '{' => {
                                depth += 1;
                                if depth > 1 {
                                    text.push('{');
                                }
                            }
                            '}' => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                                text.push('}');
                            }
                            ch => text.push(ch),
                        }
                        k += 1;
                    }
                    let mut nodes = Vec::new();
                    if text.contains("\\quad") {
                        nodes.push(Node::glue(Glue::fixed(self.text_quad())));
                    }
                    if let Some(last) = seps.last_mut() {
                        *last = ColSep::At(nodes);
                    }
                }
                '*' => {
                    // *{n}{spec}
                    let rest: String = b[k + 1..].iter().collect();
                    if let Some((n, spec, used)) = parse_star(&rest) {
                        let expanded = spec.repeat(n);
                        let (c2, s2) = self.parse_colspec(&expanded);
                        seps.pop();
                        cols.extend(c2);
                        seps.extend(s2);
                        k += used;
                    }
                }
                _ => {}
            }
            k += 1;
        }
        if cols.is_empty() {
            cols.push(ColAlign::Center);
            seps.push(ColSep::Default);
        }
        (cols, seps)
    }

    // ---- dimensions --------------------------------------------------------------

    /// Reads a dimension from the `MathChar` nodes after a `\kern`.
    fn scan_dimen_nodes(&mut self, ids: &[NodeId], mu_ok: bool) -> (Option<Scaled>, usize) {
        let (d, _, n) = self.scan_glue_nodes(ids, mu_ok);
        (d, n)
    }

    /// Reads a glue (or dimension) from `MathChar` nodes. Returns the
    /// natural size, the full glue, and the number of nodes used.
    fn scan_glue_nodes(
        &mut self,
        ids: &[NodeId],
        mu_ok: bool,
    ) -> (Option<Scaled>, Option<Glue>, usize) {
        // collect up to 40 characters
        let mut s = String::new();
        let mut ends = Vec::new();
        for (k, &id) in ids.iter().enumerate().take(60) {
            match self.ast.kind(id) {
                NodeKind::MathChar { ch, .. } => s.push(*ch),
                NodeKind::Space => s.push(' '),
                NodeKind::Text(t) => s.push_str(self.ast.str(*t)),
                _ => break,
            }
            ends.push((s.len(), k + 1));
        }
        let Some((g, used)) = parse_glue(&s, mu_ok, self.unit_env()) else {
            return (None, None, 0);
        };
        let nodes = ends
            .iter()
            .find(|&&(len, _)| len >= used)
            .map_or(ids.len().min(ends.len()), |&(_, k)| k);
        (Some(g.width), Some(g), nodes)
    }

    fn unit_env(&self) -> UnitEnv {
        let f = self.store.get(self.fonts.text_fonts[0]);
        UnitEnv {
            em: f.quad(),
            ex: f.x_height(),
        }
    }

    fn parse_dimen_str(&self, s: &str, mu_ok: bool) -> Option<Scaled> {
        parse_glue(s.trim(), mu_ok, self.unit_env()).map(|(g, _)| g.width)
    }

    fn parse_glue_str(&self, s: &str, mu_ok: bool) -> Option<Glue> {
        parse_glue(s.trim(), mu_ok, self.unit_env()).map(|(g, _)| g)
    }
}

/// Small box helpers.
struct BoxNodeLike;

impl BoxNodeLike {
    /// `\strut` in math: `\copy\strutbox`.
    fn strut(p: &MathParams) -> Node {
        Node::HList(Arc::new(folio_layout::BoxNode {
            height: p.strut_height,
            depth: p.strut_depth,
            ..folio_layout::BoxNode::default()
        }))
    }
}

/// A deferred construct as the nucleus of a noad of class `kind`, so that
/// scripts attach to it as they do in TeX (where it is a box or a group).
fn deferred(kind: NoadKind, d: Deferred) -> Item {
    Item::noad(kind, Field::MList(vec![Item::Deferred(Box::new(d))]))
}

/// `\sqrtsign`'s delimiter: `\radical"270370`.
fn cm_sqrt_delim() -> DelimCode {
    DelimCode {
        class: 0,
        small_fam: Fam::SY,
        small_ch: 0x70,
        large_fam: Fam::EX,
        large_ch: 0x70,
    }
}

/// amsopn's operator names: (text, limits).
pub(crate) fn operator_name(name: &str) -> Option<(&'static str, Limits)> {
    use Limits::{NoLimits as O, Normal as M};
    Some(match name {
        "arccos" => ("arccos", O),
        "arcsin" => ("arcsin", O),
        "arctan" => ("arctan", O),
        "arg" => ("arg", O),
        "cos" => ("cos", O),
        "cosh" => ("cosh", O),
        "cot" => ("cot", O),
        "coth" => ("coth", O),
        "csc" => ("csc", O),
        "deg" => ("deg", O),
        "det" => ("det", M),
        "dim" => ("dim", O),
        "exp" => ("exp", O),
        "gcd" => ("gcd", M),
        "hom" => ("hom", O),
        "inf" => ("inf", M),
        "injlim" => ("inj lim", M),
        "ker" => ("ker", O),
        "lg" => ("lg", O),
        "lim" => ("lim", M),
        "liminf" => ("lim inf", M),
        "limsup" => ("lim sup", M),
        "ln" => ("ln", O),
        "log" => ("log", O),
        "max" => ("max", M),
        "min" => ("min", M),
        "Pr" => ("Pr", M),
        "projlim" => ("proj lim", M),
        "sec" => ("sec", O),
        "sin" => ("sin", O),
        "sinh" => ("sinh", O),
        "sup" => ("sup", M),
        "tan" => ("tan", O),
        "tanh" => ("tanh", O),
        _ => return None,
    })
}

/// §1186: a group holding a single ord noad without scripts is its nucleus.
pub(crate) fn simplify(mut l: MList) -> Field {
    if l.len() == 1 {
        if let Item::Noad(n) = &l[0] {
            if matches!(n.kind, NoadKind::Ord) && n.sub.is_empty() && n.sup.is_empty() {
                if let Some(Item::Noad(n)) = l.pop() {
                    return n.nucleus;
                }
            }
        }
    }
    Field::MList(l)
}

/// A group that is never simplified (e.g. it starts with a kern).
fn simplify_keep(l: MList) -> Field {
    simplify(l)
}

/// amsmath's `\binrel@`: the class `\overset` gives its result.
fn binrel_class(base: &MList) -> NoadKind {
    if let [Item::Noad(n)] = base.as_slice() {
        match n.kind {
            NoadKind::Bin => return NoadKind::Bin,
            NoadKind::Rel => return NoadKind::Rel,
            _ => {}
        }
    }
    NoadKind::Ord
}

fn neg(g: Glue) -> Glue {
    Glue {
        width: -g.width,
        stretch: -g.stretch,
        shrink: -g.shrink,
        ..g
    }
}

/// `*{n}{spec}` → (n, spec, characters used after the `*`).
fn parse_star(s: &str) -> Option<(usize, String, usize)> {
    let b: Vec<char> = s.chars().collect();
    let mut k = 0;
    let mut groups = Vec::new();
    while groups.len() < 2 && k < b.len() {
        if b[k] != '{' {
            return None;
        }
        let mut depth = 0;
        let mut text = String::new();
        while k < b.len() {
            match b[k] {
                '{' => {
                    depth += 1;
                    if depth > 1 {
                        text.push('{');
                    }
                }
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    text.push('}');
                }
                c => text.push(c),
            }
            k += 1;
        }
        k += 1;
        groups.push(text);
    }
    let n: usize = groups.first()?.trim().parse().ok()?;
    Some((n.min(64), groups.get(1)?.clone(), k))
}

/// Font-relative units.
#[derive(Clone, Copy)]
pub(crate) struct UnitEnv {
    pub em: Scaled,
    pub ex: Scaled,
}

/// TeX's `scan_glue`/`scan_dimen` on a string (§448–§463): `[-+]number unit
/// [plus ..] [minus ..]`. Returns the glue and the bytes used.
pub(crate) fn parse_glue(s: &str, mu_ok: bool, env: UnitEnv) -> Option<(Glue, usize)> {
    let (w, mut pos, _) = parse_dimen(s, 0, mu_ok, env, false)?;
    let mut g = Glue::fixed(w);
    let rest = |p: usize| s.get(p..).unwrap_or("");
    let skip_ws = |p: usize| p + rest(p).len() - rest(p).trim_start().len();
    let p = skip_ws(pos);
    if rest(p).starts_with("plus") {
        if let Some((v, np, o)) = parse_dimen(s, p + 4, mu_ok, env, true) {
            g.stretch = v;
            g.stretch_order = o;
            pos = np;
        }
    }
    let p = skip_ws(pos);
    if rest(p).starts_with("minus") {
        if let Some((v, np, o)) = parse_dimen(s, p + 5, mu_ok, env, true) {
            g.shrink = v;
            g.shrink_order = o;
            pos = np;
        }
    }
    Some((g, pos))
}

fn parse_dimen(
    s: &str,
    start: usize,
    mu_ok: bool,
    env: UnitEnv,
    fil_ok: bool,
) -> Option<(Scaled, usize, Order)> {
    let b = s.as_bytes();
    let mut p = start;
    let mut neg = false;
    loop {
        match b.get(p) {
            Some(b' ' | b'+') => p += 1,
            Some(b'-') => {
                neg = !neg;
                p += 1;
            }
            _ => break,
        }
    }
    let int_start = p;
    while b.get(p).is_some_and(u8::is_ascii_digit) {
        p += 1;
    }
    let int: i32 = s.get(int_start..p)?.parse().unwrap_or(0);
    let mut digits = String::new();
    if matches!(b.get(p), Some(b'.' | b',')) {
        p += 1;
        let ds = p;
        while b.get(p).is_some_and(u8::is_ascii_digit) {
            p += 1;
        }
        s.get(ds..p)?.clone_into(&mut digits);
    }
    if p == int_start {
        return None;
    }
    while b.get(p) == Some(&b' ') {
        p += 1;
    }
    let unit = s.get(p..)?;
    let frac = folio_layout::scaled::round_decimals(&digits);
    let rel = |v: Scaled| Scaled(nx_plus_y(int, v.0, v.xn_over_d(frac, 65536).0));
    let (val, used, order) = if fil_ok && unit.starts_with("fil") {
        let mut n = 3;
        let mut o = Order::Fil;
        while unit.as_bytes().get(n) == Some(&b'l') {
            n += 1;
            o = match o {
                Order::Fil => Order::Fill,
                _ => Order::Filll,
            };
        }
        (Scaled(int * 65536 + frac), n, o)
    } else if unit.starts_with("em") {
        (rel(env.em), 2, Order::Normal)
    } else if unit.starts_with("ex") {
        (rel(env.ex), 2, Order::Normal)
    } else if unit.starts_with("mu") {
        if !mu_ok {
            return None;
        }
        (Scaled(int * 65536 + frac), 2, Order::Normal)
    } else {
        let key = unit.get(..2)?;
        let u = folio_layout::Unit::from_keyword(key)?;
        (Scaled::from_unit(int, &digits, u), 2, Order::Normal)
    };
    let val = if neg { -val } else { val };
    Some((val, p + used, order))
}

fn nx_plus_y(n: i32, x: i32, y: i32) -> i32 {
    let v = i64::from(n) * i64::from(x) + i64::from(y);
    v.clamp(-0o7_777_777_777, 0o7_777_777_777) as i32
}

#[cfg(test)]
mod dispatch_names;

/// The `|` rules at each separator position of an array preamble (array.sty `\vline`);
/// empty when there are none.
fn colspec_vrules(s: &str) -> Vec<u8> {
    let mut out = vec![0u8];
    let mut depth = 0;
    let mut skip_group = false;
    for ch in s.chars() {
        match ch {
            '{' => {
                depth += 1;
            }
            '}' => {
                depth -= 1;
                if depth == 0 {
                    skip_group = false;
                }
            }
            _ if depth > 0 || skip_group => {}
            '@' | '!' | '>' | '<' => skip_group = true,
            'l' | 'c' | 'r' => out.push(0),
            '|' => {
                if let Some(last) = out.last_mut() {
                    *last = last.saturating_add(1);
                }
            }
            _ => {}
        }
    }
    if out.iter().all(|&n| n == 0) {
        out.clear();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env() -> UnitEnv {
        UnitEnv {
            em: Scaled::pt(10),
            ex: Scaled::from_decimal(4, "30554"),
        }
    }

    #[test]
    fn s6_5_dimensions_parse_like_tex() {
        let (g, n) = parse_glue("3pt", false, env()).expect("glue");
        assert_eq!((g.width, n), (Scaled::pt(3), 3));
        let (g, _) = parse_glue("-1.5pt plus 1fil", false, env()).expect("glue");
        assert_eq!(g.width, -Scaled::from_decimal(1, "5"));
        assert_eq!(g.stretch_order, Order::Fil);
        let (g, _) = parse_glue("2mu", true, env()).expect("glue");
        assert_eq!(g.width, Scaled::pt(2));
        assert!(parse_glue("2mu", false, env()).is_none());
        let (g, _) = parse_glue(".5em", false, env()).expect("glue");
        assert_eq!(g.width, Scaled::pt(5));
    }
}
