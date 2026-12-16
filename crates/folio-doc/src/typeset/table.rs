//! `tabular`, `tabular*`, `tabularx`, `longtable` and booktabs rules (SPEC §5.8, *tabular*).
//!
//! A table is array.sty's `\halign`: every column has a template (left material, the cell,
//! right material: `\tabcolsep`s, `@{..}` and `|` rules), a `\multicolumn` replaces the
//! templates it spans by its own, cells of `l`/`c`/`r` are hboxes and `p`/`m`/`b` cells
//! are paragraphs in a `\vtop`/lowered `\vbox`/`\vbox` with the `\@arstrutbox` struts,
//! and rows are stacked without interline glue between the `\noalign` rules.

use super::{hbox_nat, hbox_to, vbox_nat, Engine, VItem};
use crate::class;
use crate::tree::{Cell, ColAlign, Column, HRule, Node, ParDecl, Tabular, TabularKind};
use folio_layout::{BoxNode, Glue, Node as LNode, NodeList, Rule, Scaled};

/// A typeset cell: its content box, the columns it spans and, for a `\multicolumn`, its
/// own template sides.
struct Typed {
    b: BoxNode,
    span: usize,
    own: Option<(Vec<Bit>, Vec<Bit>, Option<Column>)>,
}

/// The material at a column boundary.
enum Sep {
    None,
    /// `@{x}`: replaces both `\tabcolsep`s
    At(BoxNode),
    /// `!{x}`: between the `\tabcolsep`s, like a rule
    Bang(BoxNode),
}

/// One piece of a template side.
#[derive(Clone)]
enum Bit {
    /// `\hskip\tabcolsep` (or `\doublerulesep` between rules)
    Kern(Scaled),
    /// `\vline`: a rule of `\arrayrulewidth` and the row's height and depth
    VRule,
    /// `@{..}` material
    Sep(BoxNode),
}

fn bits_width(bits: &[Bit], arw: Scaled) -> Scaled {
    bits.iter().fold(Scaled::ZERO, |a, b| {
        a + match b {
            Bit::Kern(k) => *k,
            Bit::VRule => arw,
            Bit::Sep(s) => s.width,
        }
    })
}

fn emit(bits: &[Bit], arw: Scaled, out: &mut NodeList) {
    for b in bits {
        out.push(match b {
            Bit::Kern(k) => LNode::kern(*k),
            Bit::VRule => LNode::Rule(Rule {
                width: Some(arw),
                height: None,
                depth: None,
            }),
            Bit::Sep(s) => s.clone().into_hlist(),
        });
    }
}

/// `n` `|` rules, `\doublerulesep` apart.
fn rules(n: u8, drs: Scaled, out: &mut Vec<Bit>) {
    for k in 0..n {
        if k > 0 {
            out.push(Bit::Kern(drs));
        }
        out.push(Bit::VRule);
    }
}

/// `d` times the factor `f` (16.16), as TeX scans `⟨decimal⟩⟨internal dimen⟩`
/// (§455: `nx_plus_y(n, d, xn_over_d(d, frac, 2^16))`).
pub(crate) fn tex_factor(d: Scaled, f: i32) -> Scaled {
    let neg = f < 0;
    let f = f.unsigned_abs();
    let (n, frac) = ((f >> 16) as i32, (f & 0xFFFF) as i32);
    let v = d.mul_int(n) + d.xn_over_d(frac, 65_536);
    if neg {
        -v
    } else {
        v
    }
}

/// LaTeX's `\strutbox` for a `\baselineskip`: `.7\baselineskip` high, `.3\baselineskip`
/// deep (TeX's decimal factors: `.7` is 45875/2^16, `.3` is 19661/2^16).
pub(crate) fn strutbox(bs: Scaled) -> (Scaled, Scaled) {
    (tex_factor(bs, 45_875), tex_factor(bs, 19_661))
}

/// TeX's `half`.
fn half(x: Scaled) -> Scaled {
    if x.0 % 2 != 0 {
        Scaled((x.0 + 1).div_euclid(2))
    } else {
        Scaled(x.0 / 2)
    }
}

/// The booktabs dimensions, evaluated when the package is loaded (SPEC §5.8).
#[derive(Clone, Copy)]
struct Booktabs {
    heavy: Scaled,
    light: Scaled,
    cmid: Scaled,
    above: Scaled,
    below: Scaled,
    kern: Scaled,
    addspace: Scaled,
}

/// The vertical material of the rules above a row (SPEC §5.8, booktabs' rule classes).
struct RuleState {
    /// booktabs' `\@lastruleclass`: 0 after a row, 1 after a rule, 2 after a space
    last: u8,
}

impl Engine<'_> {
    /// The material of a boundary: `@{x}`, `!{x}` (stored as `\tabcolsep x \tabcolsep`)
    /// or nothing.
    fn sep_of(&mut self, nodes: Option<&Vec<Node>>) -> Sep {
        let Some(n) = nodes else { return Sep::None };
        let is_sep = |x: Option<&Node>| matches!(x, Some(Node::Kern(l)) if l.0 == "\\tabcolsep");
        if n.len() >= 2 && is_sep(n.first()) && is_sep(n.last()) {
            Sep::Bang(self.hbox_of(&n[1..n.len() - 1]))
        } else {
            Sep::At(self.hbox_of(n))
        }
    }

    /// The template sides of column `j` of the table's preamble: the material at
    /// boundary `j` that array.sty puts in the column's u-part and the material at
    /// boundary `j + 1` that goes in its v-part.
    fn column_sides(
        t: &Tabular,
        j: usize,
        seps: &[Sep],
        tabcolsep: Scaled,
        drs: Scaled,
    ) -> (Vec<Bit>, Vec<Bit>) {
        let ncols = t.columns.len().max(1);
        let nrules = |i: usize| {
            if i < t.columns.len() {
                t.columns[i].rules_before
            } else {
                t.trailing_rules
            }
        };
        let mut left = Vec::new();
        if j == 0 {
            rules(nrules(0), drs, &mut left);
            match &seps[0] {
                Sep::None => left.push(Bit::Kern(tabcolsep)),
                Sep::At(b) => left.push(Bit::Sep(b.clone())),
                Sep::Bang(b) => left.extend([Bit::Sep(b.clone()), Bit::Kern(tabcolsep)]),
            }
        } else if !matches!(seps[j], Sep::At(_)) {
            left.push(Bit::Kern(tabcolsep));
        }
        let mut right = Vec::new();
        match &seps[j + 1] {
            Sep::None => right.push(Bit::Kern(tabcolsep)),
            Sep::At(b) => right.push(Bit::Sep(b.clone())),
            Sep::Bang(b) => right.extend([Bit::Kern(tabcolsep), Bit::Sep(b.clone())]),
        }
        let _ = ncols;
        rules(nrules(j + 1), drs, &mut right);
        (left, right)
    }

    /// The template sides of a `\multicolumn`'s own spec.
    fn multicolumn_sides(
        &mut self,
        spec: &(Vec<Column>, u8, Option<Vec<Node>>),
        tabcolsep: Scaled,
        drs: Scaled,
    ) -> (Vec<Bit>, Vec<Bit>) {
        let (cols, trailing, tsep) = spec;
        let first = cols.first();
        let mut left = Vec::new();
        rules(first.map_or(0, |f| f.rules_before), drs, &mut left);
        match self.sep_of(first.and_then(|f| f.sep_before.as_ref())) {
            Sep::None => left.push(Bit::Kern(tabcolsep)),
            Sep::At(b) => left.push(Bit::Sep(b)),
            Sep::Bang(b) => left.extend([Bit::Sep(b), Bit::Kern(tabcolsep)]),
        }
        let mut right = Vec::new();
        match self.sep_of(tsep.as_ref()) {
            Sep::None => right.push(Bit::Kern(tabcolsep)),
            Sep::At(b) => right.push(Bit::Sep(b)),
            Sep::Bang(b) => right.extend([Bit::Kern(tabcolsep), Bit::Sep(b)]),
        }
        rules(*trailing, drs, &mut right);
        (left, right)
    }

    /// A cell's content box: an hbox for `l`/`c`/`r`, a paragraph box of `width` for
    /// `p`/`m`/`b`/`X`, with the `\@arstrutbox` struts `ar` (SPEC §5.8).
    fn cell_box(
        &mut self,
        col: &Column,
        cell: &Cell,
        width: Option<Scaled>,
        ar: (Scaled, Scaled),
    ) -> BoxNode {
        let mut nodes: Vec<Node> = col.before.clone();
        // keep: siunitx `S` column: a bare number is formatted like \num
        let plain: Option<String> = if col.numeric && cell.spec.is_none() {
            let mut s = String::new();
            let all_text = cell.content.iter().all(|n| match n {
                Node::Text(t) => {
                    s.push_str(t);
                    true
                }
                Node::Space => true,
                _ => false,
            });
            (all_text && !s.is_empty()).then_some(s)
        } else {
            None
        };
        match plain {
            Some(s) => nodes.extend(crate::packages::format_number(&s)),
            None => nodes.extend(cell.content.iter().cloned()),
        }
        nodes.extend(col.after.iter().cloned());
        let para = matches!(
            col.align,
            ColAlign::Para | ColAlign::ParaMiddle | ColAlign::ParaBottom | ColAlign::X
        );
        let Some(w) = width.filter(|_| para) else {
            return self.hbox_of(&nodes);
        };
        // keep: \@startpbox: \hsize w, \@arrayparboxrestore, \everypar{\vrule height \ht\@arstrutbox}
        self.push_state();
        self.st_mut().lengths.insert("parindent".into(), Glue::ZERO);
        self.st_mut().lengths.insert("parskip".into(), Glue::ZERO);
        self.st_mut().align = ParDecl::Justified;
        self.parbox_restore();
        let mut c = super::Ctx::new(super::CtxKind::VBox, w, Scaled::ZERO);
        c.no_indent_next = true;
        c.runin = Some(vec![super::HItem::Node(LNode::Rule(Rule {
            width: Some(Scaled::ZERO),
            height: Some(ar.0),
            depth: Some(Scaled::ZERO),
        }))]);
        self.ctx.push(c);
        self.nodes(&nodes);
        // keep: \@endpbox: \@finalstrut\@arstrutbox (\unskip, \nobreak, a strut of the depth)
        let open = if let Some(p) = self.cur_par() {
            while matches!(
                p.items.last(),
                Some(super::HItem::Space(_) | super::HItem::CtrlSpace(_))
            ) {
                p.items.pop();
            }
            true
        } else {
            false
        };
        if open {
            self.push_node(LNode::Penalty(10_000));
            self.push_node(LNode::Rule(Rule {
                width: Some(Scaled::ZERO),
                height: Some(Scaled::ZERO),
                depth: Some(ar.1),
            }));
        }
        self.par_end();
        let c = self.ctx.pop();
        self.pop_state();
        let list: NodeList = c
            .map(|c| c.v.items)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|i| match i {
                VItem::N(n) => Some(n),
                _ => None,
            })
            .collect();
        let mut b = vbox_nat(list);
        b.width = w;
        match col.align {
            ColAlign::ParaBottom => {}
            ColAlign::ParaMiddle => {
                // keep: array 2.5 \ar@align@mcell: taller than \strutbox, lowered by
                // (height - \ht\@arstrutbox + \baselineskip)/2, \baselineskip being 0
                // in the alignment
                let (sh, _) = strutbox(self.baselineskip().width);
                if b.height > sh {
                    let s = tex_factor(b.height - ar.0, 32_768);
                    b.height -= s;
                    b.depth += s;
                }
            }
            _ => {
                // keep: \vtop: the height is the first item's (a box or rule), else 0
                let first = match b.list.first() {
                    Some(LNode::HList(x) | LNode::VList(x)) => x.height,
                    Some(LNode::Rule(r)) => r.height.unwrap_or(Scaled::ZERO),
                    _ => Scaled::ZERO,
                };
                let total = b.height + b.depth;
                b.height = first;
                b.depth = total - first;
            }
        }
        hbox_nat(vec![b.into_vlist()])
    }

    /// booktabs' dimensions: .08em, .05em, .03em, .4ex, .65ex and .5em of the roman font
    /// of the normal size, as when the package is loaded.
    fn booktabs_dims(&mut self) -> Booktabs {
        let (size, _) = class::sized(
            self.doc.class.size,
            crate::tree::Size::Normal,
            &self.doc.settings.size_overrides,
        );
        let enc = if self.enc == crate::encoding::Encoding::T1 {
            "T1"
        } else {
            "OT1"
        };
        let (em, ex) = match self.nfss_font(enc, "cmr", "m", "n", size.0) {
            Some(f) => (self.fonts.get(f).quad(), self.fonts.get(f).x_height()),
            None => (self.em(), self.ex()),
        };
        // keep: TeX's decimal factors: .08 → 5243, .05 → 3277, .03 → 1966, .4 → 26214,
        // .65 → 42598, .5 → 32768 (round_decimals); `\defaultaddspace` is .5em
        let reg = |e: &Self, n: &str, d: Scaled| e.register(n).map_or(d, |g| g.width);
        Booktabs {
            heavy: reg(self, "heavyrulewidth", tex_factor(em, 5243)),
            light: reg(self, "lightrulewidth", tex_factor(em, 3277)),
            cmid: reg(self, "cmidrulewidth", tex_factor(em, 1966)),
            above: reg(self, "aboverulesep", tex_factor(ex, 26_214)),
            below: reg(self, "belowrulesep", tex_factor(ex, 42_598)),
            kern: reg(self, "cmidrulekern", tex_factor(em, 32_768)),
            addspace: tex_factor(em, 32_768),
        }
    }

    /// Typesets a tabular into a box (or, for `longtable`, into the vertical list).
    #[allow(clippy::too_many_lines)]
    pub(crate) fn tabular(&mut self, t: &Tabular) {
        self.push_state();
        self.tabular_in(t);
        self.pop_state();
        if t.kind != TabularKind::Long {
            self.push_item(super::HItem::Sf(1000));
        }
    }

    #[allow(clippy::too_many_lines)]
    fn tabular_in(&mut self, t: &Tabular) {
        let ncols = t.columns.len().max(1);
        let tabcolsep = self
            .register("tabcolsep")
            .map_or(Scaled::pt(6), |g| g.width);
        let arw = self
            .register("arrayrulewidth")
            .map_or(class::pt("0.4"), |g| g.width);
        let drs = self
            .register("doublerulesep")
            .map_or(Scaled::pt(2), |g| g.width);
        // keep: \@arstrutbox: \arraystretch × (\ht\strutbox + \extrarowheight) high and
        // \arraystretch × \dp\strutbox deep (\arraystretch is a scoped pseudo-length,
        // 1pt = 1.0)
        let stretch = self.register("@arraystretch").map_or(65_536, |g| g.width.0);
        let (sh, sd) = strutbox(self.baselineskip().width);
        let erh = self
            .register("extrarowheight")
            .map_or(Scaled::ZERO, |g| g.width);
        let ar = (tex_factor(sh + erh, stretch), tex_factor(sd, stretch));
        // keep: for \multirow in the cells
        self.st_mut()
            .lengths
            .insert("@arstrutht".into(), Glue::fixed(ar.0));
        self.st_mut()
            .lengths
            .insert("@arstrutdp".into(), Glue::fixed(ar.1));
        let bt = self.booktabs_dims();
        let mut seps: Vec<Sep> = Vec::new();
        for i in 0..=ncols {
            let sep = match i.cmp(&t.columns.len()) {
                std::cmp::Ordering::Less => t.columns[i].sep_before.as_ref(),
                std::cmp::Ordering::Equal => t.trailing_sep.as_ref(),
                std::cmp::Ordering::Greater => None,
            };
            let s = self.sep_of(sep);
            seps.push(s);
        }
        let sides: Vec<(Vec<Bit>, Vec<Bit>)> = (0..ncols)
            .map(|j| Self::column_sides(t, j, &seps, tabcolsep, drs))
            .collect();
        let side_w: Vec<Scaled> = sides
            .iter()
            .map(|(l, r)| bits_width(l, arw) + bits_width(r, arw))
            .collect();
        let default_col = Column {
            align: ColAlign::Left,
            width: None,
            before: Vec::new(),
            after: Vec::new(),
            rules_before: 0,
            sep_before: None,
            numeric: false,
        };
        let mut pw: Vec<Option<Scaled>> = (0..ncols)
            .map(|j| {
                t.columns
                    .get(j)
                    .and_then(|c| c.width.as_ref())
                    .map(|w| self.dimen_of(&w.0))
            })
            .collect();
        let target = t.width.as_ref().map(|w| self.dimen_of(&w.0));
        // keep: tabularx: X = (target - the other templates) / (number of X columns)
        let is_x = |j: usize| t.columns.get(j).is_some_and(|c| c.align == ColAlign::X);
        let nx = (0..ncols).filter(|&j| is_x(j)).count();
        let span_x = |cell: &Cell| {
            cell.spec
                .as_ref()
                .and_then(|s| s.0.first())
                .is_some_and(|c| c.align == ColAlign::X && c.width.is_none())
        };
        let has_span_x = t.rows.iter().any(|r| r.cells.iter().any(span_x));
        let mut span_xw: Option<Scaled> = None;
        if let (Some(tw), true) = (target, nx > 0 || has_span_x) {
            let mut nat = vec![Scaled::ZERO; ncols];
            for r in &t.rows {
                let mut ci = 0;
                for cell in &r.cells {
                    if ci >= ncols {
                        break;
                    }
                    if cell.span == 1 && cell.spec.is_none() && pw[ci].is_none() && !is_x(ci) {
                        let col = t.columns[ci].clone();
                        let b = self.cell_box(&col, cell, None, ar);
                        nat[ci] = nat[ci].max(b.width);
                    }
                    ci += cell.span;
                }
            }
            let mut others = Scaled::ZERO;
            for j in 0..ncols {
                others += side_w[j];
                if !is_x(j) {
                    others += pw[j].unwrap_or(nat[j]);
                }
            }
            if nx > 0 {
                let xw = (tw - others).div_int(nx as i32).max(Scaled::pt(1));
                for (j, w) in pw.iter_mut().enumerate() {
                    if is_x(j) {
                        *w = Some(xw);
                    }
                }
                span_xw = Some(xw);
            } else {
                // keep: tabularx counts the X of a \multicolumn too and iterates until the
                // table is \TX@target wide: without X templates the widest such cell fills it
                let mut best: Option<Scaled> = None;
                for r in &t.rows {
                    let mut ci = 0;
                    for cell in &r.cells {
                        if let (true, Some(spec)) = (span_x(cell), &cell.spec) {
                            let (l, rr) = self.multicolumn_sides(spec, tabcolsep, drs);
                            let end = (ci + cell.span).min(ncols);
                            let outside = (0..ncols)
                                .filter(|&j| j < ci || j >= end)
                                .fold(Scaled::ZERO, |a, j| a + side_w[j] + pw[j].unwrap_or(nat[j]));
                            let w = tw - outside - bits_width(&l, arw) - bits_width(&rr, arw);
                            best = Some(best.map_or(w, |b: Scaled| b.min(w)));
                        }
                        ci += cell.span;
                    }
                }
                span_xw = best.map(|w| w.max(Scaled::pt(1)));
            }
        }
        let mut typed: Vec<Vec<Typed>> = Vec::new();
        for r in &t.rows {
            let mut row = Vec::new();
            let mut ci = 0;
            for cell in &r.cells {
                if let Some(spec) = &cell.spec {
                    let col = spec.0.first().cloned();
                    let (l, rr) = self.multicolumn_sides(spec, tabcolsep, drs);
                    let c = col.clone().unwrap_or_else(|| default_col.clone());
                    let w = match c.width.as_ref() {
                        Some(w) => Some(self.dimen_of(&w.0)),
                        None if c.align == ColAlign::X => span_xw,
                        None => None,
                    };
                    let b = self.cell_box(&c, cell, w, ar);
                    row.push(Typed {
                        b,
                        span: cell.span,
                        own: Some((l, rr, col)),
                    });
                } else {
                    let col = t.columns.get(ci).unwrap_or(&default_col).clone();
                    let w = pw.get(ci).copied().flatten();
                    let b = self.cell_box(&col, cell, w, ar);
                    row.push(Typed {
                        b,
                        span: 1,
                        own: None,
                    });
                }
                ci += cell.span;
            }
            typed.push(row);
        }
        let mut widths: Vec<Scaled> = pw.iter().map(|w| w.unwrap_or(Scaled::ZERO)).collect();
        for row in &typed {
            let mut ci = 0;
            for c in row {
                if c.own.is_none() && ci < ncols && pw[ci].is_none() {
                    widths[ci] = widths[ci].max(c.b.width);
                }
                ci += c.span;
            }
        }
        let natural_of = |widths: &[Scaled]| {
            widths
                .iter()
                .zip(&side_w)
                .fold(Scaled::ZERO, |a, (w, s)| a + *w + *s)
        };
        // keep: a \multicolumn wider than its columns widens the last one (TeX §801), shorter
        // spans first
        let mut spans: Vec<(usize, usize, Scaled)> = Vec::new();
        for row in &typed {
            let mut ci = 0;
            for c in row {
                if let Some((l, r, _)) = &c.own {
                    if ci < ncols {
                        let end = (ci + c.span).min(ncols);
                        spans.push((ci, end, bits_width(l, arw) + c.b.width + bits_width(r, arw)));
                    }
                }
                ci += c.span;
            }
        }
        spans.sort_by_key(|s| s.1 - s.0);
        // keep: the tabskip of tabular* is known only after the columns; spans are measured
        // without it, as TeX does (tabskip glue is set after the column widths)
        for &(a, b, need) in &spans {
            let mut avail = Scaled::ZERO;
            for k in a..b {
                avail += widths[k] + side_w[k];
            }
            if need > avail {
                widths[b - 1] += need - avail;
            }
        }
        let natural = natural_of(&widths);
        let extra = match (t.kind, target, nx) {
            (TabularKind::Wide, Some(tw), 0) if t.spread && tw > natural && ncols > 1 => {
                (tw - natural).div_int(ncols as i32 - 1)
            }
            _ => Scaled::ZERO,
        };
        let tpl: Vec<Scaled> = (0..ncols).map(|j| widths[j] + side_w[j]).collect();
        let x_of = |j: usize| -> Scaled {
            let mut x = Scaled::ZERO;
            for k in 0..j {
                x += tpl[k] + extra;
            }
            x
        };
        let span_w = |a: usize, b: usize| -> Scaled {
            let mut w = Scaled::ZERO;
            for k in a..b {
                w += tpl[k];
                if k > a {
                    w += extra;
                }
            }
            w
        };
        let total_w = natural + extra.mul_int(ncols.saturating_sub(1) as i32);
        let mut row_boxes: Vec<(NodeList, Option<BoxNode>, NodeList)> = Vec::new();
        let mut rownum = 0u32; // keep: rows with cells, for \rowcolors
        let mut rs = RuleState { last: 0 };
        for (ri, r) in t.rows.iter().enumerate() {
            let next_is_row = !r.cells.is_empty();
            let pre = self.rules_above(
                &r.rules_above,
                next_is_row,
                &mut rs,
                (arw, drs, bt),
                &x_of,
                &span_w,
                ncols,
                total_w,
            );
            if r.cells.is_empty() {
                row_boxes.push((pre, None, Vec::new()));
                continue;
            }
            rs.last = 0;
            let row = &typed[ri];
            rownum += 1;
            let mut h_list: NodeList = Vec::new();
            let mut ci = 0;
            let mut ht = ar.0;
            let mut dp = ar.1;
            for (k, c) in row.iter().enumerate() {
                if ci >= ncols {
                    break;
                }
                let end = (ci + c.span).min(ncols);
                if ci > 0 {
                    h_list.push(LNode::kern(extra));
                }
                let (left, right, col) = match &c.own {
                    Some((l, r, col)) => (l, r, col.as_ref()),
                    None => (&sides[ci].0, &sides[ci].1, t.columns.get(ci)),
                };
                let w = span_w(ci, end) - bits_width(left, arw) - bits_width(right, arw);
                ht = ht.max(c.b.height);
                dp = dp.max(c.b.depth);
                emit(left, arw, &mut h_list);
                // colortbl background (SPEC §5.9): the cell plus \tabcolsep each side
                if let Some(bg) =
                    self.cell_color(&r.cells[0].content, &r.cells[k].content, col, rownum)
                {
                    h_list.extend(super::color::cell_backdrop(bg, tabcolsep, w, tabcolsep));
                }
                let align = col.map_or(ColAlign::Left, |c| c.align);
                h_list.push(aligned(c.b.clone(), align, w).into_hlist());
                emit(right, arw, &mut h_list);
                ci = end;
            }
            let mut rb = hbox_nat(h_list);
            rb.width = total_w;
            // keep: \\[d]: a strut of \dp\@arstrutbox + d, or \vskip d after the row
            let mut post = Vec::new();
            if let Some(e) = r.extra.as_ref().map(|e| self.dimen_of(&e.0)) {
                match e.cmp(&Scaled::ZERO) {
                    std::cmp::Ordering::Greater => dp = dp.max(ar.1 + e),
                    std::cmp::Ordering::Less => post.push(LNode::kern(e)),
                    std::cmp::Ordering::Equal => {}
                }
            }
            rb.height = ht;
            rb.depth = dp;
            row_boxes.push((pre, Some(rb), post));
        }
        if t.kind == TabularKind::Long {
            self.longtable_out(t, row_boxes, total_w);
            return;
        }
        let mut vlist: NodeList = Vec::new();
        for (pre, rb, post) in row_boxes {
            vlist.extend(pre);
            if let Some(rb) = rb {
                vlist.push(rb.into_hlist());
            }
            vlist.extend(post);
        }
        self.color_table_rules(&mut vlist);
        let first = match vlist.first() {
            Some(LNode::HList(x) | LNode::VList(x)) => x.height,
            Some(LNode::Rule(r)) => r.height.unwrap_or(Scaled::ZERO),
            _ => Scaled::ZERO,
        };
        let mut b = vbox_nat(vlist);
        b.width = total_w;
        let total = b.height + b.depth;
        match t.pos {
            // keep: \vtop: the first item's height
            't' => {
                b.height = first;
                b.depth = total - first;
            }
            'b' => {}
            _ => {
                // keep: \vcenter: centred on the math axis
                let size = self.size_sp();
                let axis = Scaled(size).xn_over_d(25, 100);
                b.height = half(total) + axis;
                b.depth = total - b.height;
            }
        }
        self.push_node(b.into_vlist());
    }

    /// The vertical material of the rules above a row: `\hline`, `\cline`, booktabs
    /// rules and spaces (SPEC §5.8). `row_follows`: a row comes after the last rule.
    #[allow(clippy::too_many_arguments)]
    fn rules_above(
        &mut self,
        list: &[HRule],
        row_follows: bool,
        rs: &mut RuleState,
        (arw, drs, bt): (Scaled, Scaled, Booktabs),
        x_of: &dyn Fn(usize) -> Scaled,
        span_w: &dyn Fn(usize, usize) -> Scaled,
        ncols: usize,
        total_w: Scaled,
    ) -> NodeList {
        let _ = row_follows;
        let mut pre = Vec::new();
        let full = |h: Scaled| {
            LNode::Rule(Rule {
                width: None,
                height: Some(h),
                depth: Some(Scaled::ZERO),
            })
        };
        // keep: is the item after k a booktabs rule (booktabs' \@BTendrule look-ahead)?
        let next_bt = |k: usize| {
            matches!(
                list.get(k + 1),
                Some(
                    HRule::Top
                        | HRule::Mid
                        | HRule::Bottom
                        | HRule::Space(_)
                        | HRule::Partial { booktabs: true, .. }
                )
            )
        };
        for (k, rule) in list.iter().enumerate() {
            match rule {
                HRule::Hline => {
                    pre.push(full(arw));
                    if matches!(list.get(k + 1), Some(HRule::Hline)) {
                        pre.push(LNode::kern(drs));
                    }
                    rs.last = 0;
                }
                HRule::Top | HRule::Mid | HRule::Bottom => {
                    let (h, above, below) = match rule {
                        HRule::Top => (bt.heavy, Scaled::ZERO, bt.below),
                        HRule::Mid => (bt.light, bt.above, bt.below),
                        _ => (bt.heavy, bt.above, Scaled::ZERO),
                    };
                    match rs.last {
                        0 => pre.push(LNode::kern(above)),
                        1 => pre.push(LNode::kern(drs)),
                        _ => {}
                    }
                    pre.push(full(h));
                    if next_bt(k) {
                        rs.last = 1;
                    } else {
                        rs.last = 0;
                        pre.push(LNode::kern(below));
                    }
                }
                HRule::Space(len) => {
                    // keep: \defaultaddspace is .5em when booktabs is loaded
                    let d = if len.0.trim() == "\\defaultaddspace" {
                        self.register("defaultaddspace")
                            .map_or(bt.addspace, |g| g.width)
                    } else {
                        self.dimen_of(&len.0)
                    };
                    pre.push(LNode::kern(d));
                    rs.last = if next_bt(k) { 2 } else { 0 };
                }
                HRule::Partial {
                    from,
                    to,
                    booktabs,
                    trim,
                } => {
                    let a = (*from).clamp(1, ncols) - 1;
                    let b = (*to).clamp(a + 1, ncols);
                    let x0 = x_of(a);
                    let w = span_w(a, b);
                    let (h, kl, kr) = if *booktabs {
                        (
                            bt.cmid,
                            if trim.0 { bt.kern } else { Scaled::ZERO },
                            if trim.1 { bt.kern } else { Scaled::ZERO },
                        )
                    } else {
                        (arw, Scaled::ZERO, Scaled::ZERO)
                    };
                    if *booktabs && rs.last == 0 {
                        pre.push(LNode::kern(bt.above));
                    }
                    let mut line = hbox_to(
                        vec![
                            LNode::kern(x0 + kl),
                            LNode::Rule(Rule {
                                width: Some(w - kl - kr),
                                height: Some(h),
                                depth: Some(Scaled::ZERO),
                            }),
                            LNode::glue(Glue::fil()),
                        ],
                        total_w,
                    );
                    line.height = h;
                    line.depth = Scaled::ZERO;
                    pre.push(line.into_hlist());
                    if *booktabs {
                        // keep: \@xcmidrule
                        if matches!(list.get(k + 1), Some(HRule::Partial { booktabs: true, .. })) {
                            pre.push(LNode::kern(-h));
                            rs.last = 1;
                        } else {
                            pre.push(LNode::kern(bt.below));
                            rs.last = 0;
                        }
                    } else {
                        // keep: \cline: \noalign{\vskip-\arrayrulewidth}
                        pre.push(LNode::kern(-arw));
                    }
                }
            }
        }
        pre
    }

    /// `longtable`: the rows go into the vertical list, each centred on the line.
    fn longtable_out(
        &mut self,
        t: &Tabular,
        row_boxes: Vec<(NodeList, Option<BoxNode>, NodeList)>,
        total_w: Scaled,
    ) {
        self.par_end();
        let pad_left = Glue::fil();
        // keep: \LTpre = \bigskipamount
        self.vskip(Glue::new(Scaled::pt(12), Scaled::pt(4), Scaled::pt(4)));
        let lw = self.line_width();
        let centred = |n: LNode| {
            hbox_to(
                vec![LNode::glue(Glue::fil()), n, LNode::glue(Glue::fil())],
                lw,
            )
            .into_hlist()
        };
        if let Some(cap) = &t.caption {
            let nodes = vec![
                Node::Text(cap.label.clone()),
                Node::Text(":".into()),
                Node::Space,
            ];
            let mut all = nodes;
            all.extend(cap.text.iter().cloned());
            let b = self.hbox_of(&all);
            let line = hbox_to(
                vec![
                    LNode::glue(pad_left),
                    b.into_hlist(),
                    LNode::glue(Glue::fil()),
                ],
                lw,
            );
            self.ctx_last().v.prev_depth = None;
            self.vpush(line.into_hlist());
            self.vpush(LNode::Penalty(10_000));
            self.vskip(Glue::fixed(class::pt("6")));
        }
        for (pre, rb, post) in row_boxes {
            for p in pre.into_iter().chain(post) {
                let n = match p {
                    LNode::HList(b) => centred(LNode::HList(b)),
                    LNode::Rule(r) => centred(LNode::Rule(Rule {
                        width: Some(total_w),
                        ..r
                    })),
                    other => other,
                };
                self.vpush(n);
            }
            if let Some(rb) = rb {
                self.vpush(centred(rb.into_hlist()));
                self.vpush(LNode::Penalty(0));
            }
        }
        self.vskip(Glue::new(Scaled::pt(12), Scaled::pt(4), Scaled::pt(4)));
        if let Some(c) = self.ctx.last_mut() {
            c.endpe = true;
        }
    }
}

fn aligned(b: BoxNode, align: ColAlign, w: Scaled) -> BoxNode {
    let fil = Glue::fil();
    // keep: an `l`/`c`/`r` cell is set in the template's own hbox (`\hskip..#\hfil`): infinite
    // glue in the cell (`\hfill`, `\hfil`) competes with the template's `\hfil`
    let infinite = |n: &LNode| matches!(n, LNode::Glue(g) if g.spec.stretch_order != folio_layout::Order::Normal);
    if matches!(align, ColAlign::Left | ColAlign::Right | ColAlign::Center)
        && b.shift == Scaled::ZERO
        && b.list.iter().any(infinite)
    {
        let mut list = b.list;
        match align {
            ColAlign::Right => list.insert(0, LNode::glue(fil)),
            ColAlign::Center => {
                list.insert(0, LNode::glue(fil));
                list.push(LNode::glue(fil));
            }
            _ => list.push(LNode::glue(fil)),
        }
        return hbox_to(list, w);
    }
    match align {
        ColAlign::Left
        | ColAlign::Para
        | ColAlign::ParaMiddle
        | ColAlign::ParaBottom
        | ColAlign::X => hbox_to(vec![b.into_hlist(), LNode::glue(fil)], w),
        ColAlign::Right => hbox_to(vec![LNode::glue(fil), b.into_hlist()], w),
        ColAlign::Center => hbox_to(vec![LNode::glue(fil), b.into_hlist(), LNode::glue(fil)], w),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s5_8_tabular_factor_arithmetic() {
        // SPEC §5.8: \arraystretch × dimen and the .7/.3 \strutbox use TeX's factors
        assert_eq!(tex_factor(Scaled::pt(12), 98_304), Scaled::pt(18));
        let (h, d) = strutbox(Scaled::pt(12));
        assert_eq!(h, Scaled(550_500));
        assert_eq!(d, Scaled(235_932));
        assert_eq!(tex_factor(Scaled(5), -32_768), Scaled(-2));
        assert_eq!(half(Scaled(5)), Scaled(3));
    }
}
