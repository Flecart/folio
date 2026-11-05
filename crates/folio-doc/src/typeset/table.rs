//! `tabular`, `tabular*`, `tabularx`, `longtable` and booktabs rules (SPEC §5.1).
//!
//! Cells are typeset as boxes (`l`/`c`/`r`) or top-aligned paragraphs (`p{}`, `X`),
//! column widths are the maxima of the cells, `@{}` and `|` follow the array package's
//! preamble rules, and rows get the `\@arstrut` height and depth.

use super::{hbox_nat, hbox_to, vbox_nat, Engine, VItem};
use crate::class;
use crate::tree::{Cell, ColAlign, Column, HRule, Node, ParDecl, Tabular, TabularKind};
use folio_layout::{BoxNode, Glue, Node as LNode, NodeList, Order, Rule, Scaled};

struct Typed {
    b: BoxNode,
    span: usize,
    cols: Option<(Vec<Column>, u8)>,
}

fn fil() -> Glue {
    Glue {
        stretch: Scaled::pt(1),
        stretch_order: Order::Fil,
        ..Glue::ZERO
    }
}

impl Engine<'_> {
    fn cell_box(&mut self, col: &Column, cell: &Cell, width: Option<Scaled>) -> BoxNode {
        let mut nodes: Vec<Node> = col.before.clone();
        // siunitx `S` column: a bare number is formatted like \num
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
        match (col.align, width) {
            (ColAlign::Para | ColAlign::X, Some(w)) => {
                self.push_state();
                self.st_mut().lengths.insert("parindent".into(), Glue::ZERO);
                self.st_mut().lengths.insert("parskip".into(), Glue::ZERO);
                self.st_mut().align = ParDecl::Justified;
                self.parbox_restore();
                let bs = self.baselineskip().width;
                let strut_h = bs.xn_over_d(7, 10);
                let strut_d = bs.xn_over_d(3, 10);
                let mut inner = vec![Node::NoIndent];
                inner.extend(nodes);
                let mut c = super::Ctx::new(super::CtxKind::VBox, w, Scaled::ZERO);
                c.no_indent_next = true;
                self.ctx.push(c);
                self.ensure_par();
                self.push_node(LNode::Rule(Rule {
                    width: Some(Scaled::ZERO),
                    height: Some(strut_h),
                    depth: Some(Scaled::ZERO),
                }));
                self.nodes(&inner[1..]);
                if self.cur_par().is_some() {
                    self.push_node(LNode::Rule(Rule {
                        width: Some(Scaled::ZERO),
                        height: Some(Scaled::ZERO),
                        depth: Some(strut_d),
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
                    .skip_while(|n| matches!(n, LNode::Glue(_)))
                    .collect();
                let mut b = vbox_nat(list);
                b.width = w;
                // \vtop: the height is the first line's
                let first = b
                    .list
                    .iter()
                    .find_map(|n| match n {
                        LNode::HList(x) | LNode::VList(x) => Some(x.height),
                        _ => None,
                    })
                    .unwrap_or(Scaled::ZERO);
                let total = b.height + b.depth;
                b.height = first;
                b.depth = total - first;
                hbox_nat(vec![b.into_vlist()])
            }
            _ => self.hbox_of(&nodes),
        }
    }

    fn rule_heights(&mut self) -> (Scaled, Scaled, Scaled, Scaled, Scaled) {
        // booktabs: \heavyrulewidth .08em, \lightrulewidth .05em, \cmidrulewidth .03em,
        // \aboverulesep .4ex, \belowrulesep .65ex
        let em = self.em();
        let ex = self.ex();
        (
            em.xn_over_d(8, 100),
            em.xn_over_d(5, 100),
            em.xn_over_d(3, 100),
            ex.xn_over_d(4, 10),
            ex.xn_over_d(65, 100),
        )
    }

    /// Typesets a tabular into a box (or, for `longtable`, into the vertical list).
    #[allow(clippy::too_many_lines)]
    pub(crate) fn tabular(&mut self, t: &Tabular) {
        let ncols = t.columns.len().max(1);
        let tabcolsep = self
            .register("tabcolsep")
            .map_or(Scaled::pt(6), |g| g.width);
        let arw = self
            .register("arrayrulewidth")
            .map_or(class::pt("0.4"), |g| g.width);
        // \arraystretch in effect here (a scoped pseudo-length set by \renewcommand;
        // 1pt = 1.0)
        let stretch = self
            .register("@arraystretch")
            .map_or(1.0, |g| f64::from(g.width.0) / 65_536.0);
        let bs = self.baselineskip().width;
        let strut_h = Scaled((f64::from(bs.xn_over_d(7, 10).0) * stretch).round() as i32)
            + self
                .register("extrarowheight")
                .map_or(Scaled::ZERO, |g| g.width);
        let strut_d = Scaled((f64::from(bs.xn_over_d(3, 10).0) * stretch).round() as i32);
        // fixed widths of p columns
        let mut pw: Vec<Option<Scaled>> = t
            .columns
            .iter()
            .map(|c| c.width.as_ref().map(|w| self.dimen_of(&w.0)))
            .collect();
        let target = t.width.as_ref().map(|w| self.dimen_of(&w.0));
        // first pass: natural widths of non-X cells
        let boundary = |i: usize,
                        cols: &[Column],
                        trailing_rules: u8,
                        trailing_sep: &Option<Vec<Node>>|
         -> (bool, u8) {
            // (has @-sep, rules) at boundary i
            if i < cols.len() {
                (cols[i].sep_before.is_some(), cols[i].rules_before)
            } else {
                (trailing_sep.is_some(), trailing_rules)
            }
        };
        let mut sep_boxes: Vec<Option<BoxNode>> = Vec::new();
        for i in 0..=ncols {
            let sep = if i < t.columns.len() {
                t.columns[i].sep_before.clone()
            } else {
                t.trailing_sep.clone()
            };
            sep_boxes.push(sep.map(|n| self.hbox_of(&n)));
        }
        let mut bw = Scaled::ZERO; // width of all boundaries
        let mut bwidths = Vec::new();
        for i in 0..=ncols {
            let (has_at, rules) = boundary(i, &t.columns, t.trailing_rules, &t.trailing_sep);
            let mut w = Scaled::ZERO;
            if has_at {
                w += sep_boxes[i].as_ref().map_or(Scaled::ZERO, |b| b.width);
            } else {
                if i > 0 {
                    w += tabcolsep;
                }
                if i < ncols {
                    w += tabcolsep;
                }
            }
            w += Scaled(arw.0 * i32::from(rules));
            if rules > 1 {
                w += Scaled::pt(2).mul_int(i32::from(rules) - 1);
            }
            bwidths.push(w);
            bw += w;
        }
        // X columns: width so that the total is the target
        let nx = t.columns.iter().filter(|c| c.align == ColAlign::X).count();
        if let (Some(tw), true) = (target, nx > 0) {
            let fixed: Scaled = pw
                .iter()
                .flatten()
                .copied()
                .fold(Scaled::ZERO, |a, b| a + b);
            // natural widths of l/c/r columns
            let mut nat = vec![Scaled::ZERO; ncols];
            for r in &t.rows {
                let mut ci = 0;
                for cell in &r.cells {
                    if ci >= ncols {
                        break;
                    }
                    if cell.span == 1 && pw[ci].is_none() && t.columns[ci].align != ColAlign::X {
                        let b = self.cell_box(&t.columns[ci], cell, None);
                        nat[ci] = nat[ci].max(b.width);
                    }
                    ci += cell.span;
                }
            }
            let nat_sum: Scaled = nat.iter().copied().fold(Scaled::ZERO, |a, b| a + b);
            let xw = (tw - bw - fixed - nat_sum).div_int(nx as i32);
            for (i, c) in t.columns.iter().enumerate() {
                if c.align == ColAlign::X {
                    pw[i] = Some(xw.max(Scaled::pt(1)));
                }
            }
        }
        // typeset all cells
        let mut typed: Vec<Vec<Typed>> = Vec::new();
        for r in &t.rows {
            let mut row = Vec::new();
            let mut ci = 0;
            for cell in &r.cells {
                let col = if let Some((cols, _)) = &cell.spec {
                    cols.first().cloned()
                } else {
                    t.columns.get(ci).cloned()
                };
                let col = col.unwrap_or(Column {
                    align: ColAlign::Left,
                    width: None,
                    before: Vec::new(),
                    after: Vec::new(),
                    rules_before: 0,
                    sep_before: None,
                    numeric: false,
                });
                let w = if cell.span == 1 && cell.spec.is_none() {
                    pw.get(ci).copied().flatten()
                } else {
                    col.width.as_ref().map(|w| self.dimen_of(&w.0))
                };
                let b = self.cell_box(&col, cell, w);
                row.push(Typed {
                    b,
                    span: cell.span,
                    cols: cell.spec.clone(),
                });
                ci += cell.span;
            }
            typed.push(row);
        }
        // column widths
        let mut widths = vec![Scaled::ZERO; ncols];
        for (i, w) in pw.iter().enumerate() {
            if let Some(w) = w {
                widths[i] = *w;
            }
        }
        for row in &typed {
            let mut ci = 0;
            for c in row {
                if c.span == 1 && ci < ncols && pw[ci].is_none() {
                    widths[ci] = widths[ci].max(c.b.width);
                }
                ci += c.span;
            }
        }
        // spanning cells widen the last spanned column
        for row in &typed {
            let mut ci = 0;
            for c in row {
                if c.span > 1 && ci < ncols {
                    let end = (ci + c.span).min(ncols);
                    let mut avail = Scaled::ZERO;
                    for k in ci..end {
                        avail += widths[k];
                    }
                    for k in ci + 1..end {
                        avail += bwidths[k];
                    }
                    // the multicolumn's own seps replace the outer boundaries' seps
                    let need = c.b.width + tabcolsep.mul_int(2) - tabcolsep.mul_int(2);
                    if need > avail && end > ci {
                        widths[end - 1] += need - avail;
                    }
                }
                ci += c.span;
            }
        }
        // tabular* with \extracolsep{\fill}: stretch the boundaries
        let natural: Scaled = widths.iter().copied().fold(bw, |a, b| a + b);
        let extra = match (t.kind, target, nx) {
            (TabularKind::Wide, Some(tw), 0) if tw > natural && ncols > 1 => {
                (tw - natural).div_int(ncols as i32 - 1)
            }
            _ => Scaled::ZERO,
        };
        // build rows
        let (heavy, light, cmid, above_sep, below_sep) = self.rule_heights();
        let total_w = natural + extra.mul_int(ncols.saturating_sub(1) as i32);
        let mut vlist: NodeList = Vec::new();
        let mut row_boxes: Vec<(NodeList, Option<BoxNode>)> = Vec::new();
        let mut rownum = 0u32; // rows with cells, for \rowcolors
        for (ri, r) in t.rows.iter().enumerate() {
            let mut pre = Vec::new();
            let mut prev_booktabs = false;
            for (k, rule) in r.rules_above.iter().enumerate() {
                match rule {
                    HRule::Hline => {
                        if k > 0 && matches!(r.rules_above[k - 1], HRule::Hline) {
                            pre.push(LNode::kern(Scaled::pt(2)));
                        }
                        pre.push(LNode::Rule(Rule {
                            width: None,
                            height: Some(arw),
                            depth: Some(Scaled::ZERO),
                        }));
                    }
                    HRule::Top | HRule::Mid | HRule::Bottom => {
                        let h = if matches!(rule, HRule::Mid) {
                            light
                        } else {
                            heavy
                        };
                        if !matches!(rule, HRule::Top) && !prev_booktabs {
                            pre.push(LNode::kern(above_sep));
                        }
                        pre.push(LNode::Rule(Rule {
                            width: None,
                            height: Some(h),
                            depth: Some(Scaled::ZERO),
                        }));
                        if !matches!(rule, HRule::Bottom) {
                            pre.push(LNode::kern(below_sep));
                        }
                        prev_booktabs = true;
                    }
                    HRule::Space(len) => {
                        let d = self.dimen_of(&len.0);
                        pre.push(LNode::kern(d));
                        prev_booktabs = false;
                    }
                    HRule::Partial { from, to, booktabs } => {
                        let (a, b) = ((*from).max(1) - 1, (*to).min(ncols).max(1) - 1);
                        let mut x0 = Scaled::ZERO;
                        for k in 0..a {
                            x0 += bwidths[k] + widths[k] + extra;
                        }
                        let mut w = Scaled::ZERO;
                        for k in a..=b.max(a) {
                            w += widths[k];
                            if k > a {
                                w += bwidths[k] + extra;
                            }
                        }
                        // the column's own tabcolseps
                        x0 += bwidths[a] - tabcolsep;
                        w += tabcolsep.mul_int(2);
                        let (h, trim) = if *booktabs {
                            (cmid, tabcolsep)
                        } else {
                            (arw, Scaled::ZERO)
                        };
                        if *booktabs && !prev_booktabs {
                            pre.push(LNode::kern(above_sep));
                        }
                        let line = hbox_to(
                            vec![
                                LNode::kern(x0 + trim),
                                LNode::Rule(Rule {
                                    width: Some(w - trim.mul_int(2)),
                                    height: Some(h),
                                    depth: Some(Scaled::ZERO),
                                }),
                                LNode::glue(Glue::fil()),
                            ],
                            total_w,
                        );
                        pre.push(line.into_hlist());
                        if *booktabs {
                            pre.push(LNode::kern(below_sep));
                        }
                        prev_booktabs = *booktabs;
                    }
                }
            }
            if r.cells.is_empty() {
                row_boxes.push((pre, None));
                continue;
            }
            let row = &typed[ri];
            rownum += 1;
            let mut h_list: NodeList = Vec::new();
            let mut ci = 0;
            let mut ht = strut_h;
            let mut dp = strut_d;
            for (k, c) in row.iter().enumerate() {
                if ci >= ncols {
                    break;
                }
                let end = (ci + c.span).min(ncols);
                // left boundary of this cell
                let (left_b, right_b) = if let Some((cols, trailing)) = &c.cols {
                    // \multicolumn: its own rules and seps
                    let first = cols.first();
                    let lr = first.map_or(0, |f| f.rules_before);
                    let rr = *trailing;
                    let l_has_at = first.is_some_and(|f| f.sep_before.is_some());
                    let lw = Scaled(arw.0 * i32::from(lr))
                        + if l_has_at { Scaled::ZERO } else { tabcolsep };
                    let rw = Scaled(arw.0 * i32::from(rr)) + tabcolsep;
                    let _ = k;
                    (
                        (lw, lr, if ci == 0 { None } else { Some(tabcolsep) }),
                        (rw, rr),
                    )
                } else {
                    ((Scaled::ZERO, 0, None), (Scaled::ZERO, 0))
                };
                if c.cols.is_some() {
                    // multicolumn: material = [prev right sep (if not first)] [rules] [sep] cell [sep] [rules]
                    if ci > 0 {
                        h_list.push(LNode::kern(left_b.2.unwrap_or(Scaled::ZERO) + extra));
                    }
                    for _ in 0..left_b.1 {
                        h_list.push(LNode::Rule(Rule {
                            width: Some(arw),
                            height: None,
                            depth: None,
                        }));
                    }
                    let first_col = c.cols.as_ref().and_then(|x| x.0.first());
                    let at = first_col.is_some_and(|f| f.sep_before.is_some());
                    if !at {
                        h_list.push(LNode::kern(tabcolsep));
                    }
                    // width: spanned columns + their inner boundaries + outer seps minus own seps
                    let mut w = Scaled::ZERO;
                    for kk in ci..end {
                        w += widths[kk];
                        if kk > ci {
                            w += bwidths[kk] + extra;
                        }
                    }
                    let lb = bwidths[ci] - if ci > 0 { tabcolsep } else { Scaled::ZERO };
                    let rb = bwidths[end] - if end < ncols { tabcolsep } else { Scaled::ZERO };
                    let own = left_b.0;
                    let w = w + lb + rb - own - right_b.0;
                    let align = first_col.map_or(ColAlign::Center, |f| f.align);
                    ht = ht.max(c.b.height);
                    dp = dp.max(c.b.depth);
                    // colortbl background (SPEC §5.9)
                    if let Some(bg) =
                        self.cell_color(&r.cells[0].content, &r.cells[k].content, first_col, rownum)
                    {
                        let lo = if at { Scaled::ZERO } else { tabcolsep };
                        h_list.extend(super::color::cell_backdrop(bg, lo, w, tabcolsep));
                    }
                    h_list.push(aligned(c.b.clone(), align, w).into_hlist());
                    h_list.push(LNode::kern(tabcolsep));
                    for _ in 0..right_b.1 {
                        h_list.push(LNode::Rule(Rule {
                            width: Some(arw),
                            height: None,
                            depth: None,
                        }));
                    }
                    if end < ncols {
                        // the next column's left sep
                        h_list.push(LNode::kern(
                            bwidths[end]
                                - tabcolsep
                                - Scaled(arw.0 * i32::from(t.columns[end].rules_before)),
                        ));
                        for _ in 0..t.columns[end].rules_before {
                            h_list.push(LNode::Rule(Rule {
                                width: Some(arw),
                                height: None,
                                depth: None,
                            }));
                        }
                    } else {
                        h_list.push(LNode::kern(
                            rb - Scaled(arw.0 * i32::from(t.trailing_rules)),
                        ));
                    }
                    ci = end;
                    continue;
                }
                // ordinary cell: boundary ci, then cell
                if ci == 0 || row.get(k.wrapping_sub(1)).is_none_or(|p| p.cols.is_none()) {
                    self.boundary_nodes(&mut h_list, ci, t, &sep_boxes, tabcolsep, arw, ncols);
                }
                if ci > 0 {
                    h_list.push(LNode::kern(extra));
                }
                let mut w = Scaled::ZERO;
                for kk in ci..end {
                    w += widths[kk];
                    if kk > ci {
                        w += bwidths[kk];
                    }
                }
                ht = ht.max(c.b.height);
                dp = dp.max(c.b.depth);
                let align = t.columns.get(ci).map_or(ColAlign::Left, |c| c.align);
                // colortbl background (SPEC §5.9)
                if let Some(bg) = self.cell_color(
                    &r.cells[0].content,
                    &r.cells[k].content,
                    t.columns.get(ci),
                    rownum,
                ) {
                    let (lo, ro) = super::color::overhangs(t, ci, end, tabcolsep);
                    h_list.extend(super::color::cell_backdrop(bg, lo, w, ro));
                }
                h_list.push(aligned(c.b.clone(), align, w).into_hlist());
                ci = end;
                if ci == ncols {
                    self.boundary_nodes(&mut h_list, ncols, t, &sep_boxes, tabcolsep, arw, ncols);
                }
            }
            // missing cells: fill the remaining width
            if ci < ncols {
                let mut w = Scaled::ZERO;
                for kk in ci..ncols {
                    w += widths[kk] + bwidths[kk + 1] + extra;
                }
                h_list.push(LNode::kern(w));
            }
            let mut rb = hbox_nat(h_list);
            rb.width = total_w;
            rb.height = ht;
            rb.depth = dp;
            // vertical rules extend over the row (running rules take the box height)
            let extra_space = r.extra.as_ref().map(|e| self.dimen_of(&e.0));
            if let Some(e) = extra_space {
                rb.depth += e;
            }
            row_boxes.push((pre, Some(rb)));
        }
        let longtable = t.kind == TabularKind::Long;
        if longtable {
            self.par_end();
            let pad_left = Glue::fil();
            // \LTpre = \bigskipamount
            self.vskip(Glue::new(Scaled::pt(12), Scaled::pt(4), Scaled::pt(4)));
            let lw = self.line_width();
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
            for (pre, rb) in row_boxes {
                for p in pre {
                    let n = match p {
                        LNode::HList(b) => {
                            let b = *b;
                            hbox_to(
                                vec![
                                    LNode::glue(Glue::fil()),
                                    b.into_hlist(),
                                    LNode::glue(Glue::fil()),
                                ],
                                lw,
                            )
                            .into_hlist()
                        }
                        LNode::Rule(r) => hbox_to(
                            vec![
                                LNode::glue(Glue::fil()),
                                LNode::Rule(Rule {
                                    width: Some(total_w),
                                    ..r
                                }),
                                LNode::glue(Glue::fil()),
                            ],
                            lw,
                        )
                        .into_hlist(),
                        other => other,
                    };
                    self.vpush(n);
                }
                if let Some(rb) = rb {
                    let line = hbox_to(
                        vec![
                            LNode::glue(Glue::fil()),
                            rb.into_hlist(),
                            LNode::glue(Glue::fil()),
                        ],
                        lw,
                    );
                    self.vpush(line.into_hlist());
                    self.vpush(LNode::Penalty(0));
                }
            }
            self.vskip(Glue::new(Scaled::pt(12), Scaled::pt(4), Scaled::pt(4)));
            if let Some(c) = self.ctx.last_mut() {
                c.endpe = true;
            }
            return;
        }
        for (pre, rb) in row_boxes {
            vlist.extend(pre);
            if let Some(rb) = rb {
                vlist.push(rb.into_hlist());
            }
        }
        self.color_table_rules(&mut vlist);
        let mut b = vbox_nat(vlist);
        b.width = total_w;
        let node = match t.pos {
            't' => super::inline::align_vbox(b, 't'),
            'b' => b.into_vlist(),
            _ => {
                // \vcenter: centred on the math axis
                let total = b.height + b.depth;
                let size = self.size_sp();
                let axis = Scaled(size).xn_over_d(25, 100);
                b.height = total.div_int(2) + axis;
                b.depth = total - b.height;
                b.into_vlist()
            }
        };
        self.push_node(node);
        self.push_item(super::HItem::Sf(1000));
        let _ = fil;
    }

    #[allow(clippy::too_many_arguments)]
    fn boundary_nodes(
        &mut self,
        out: &mut NodeList,
        i: usize,
        t: &Tabular,
        sep_boxes: &[Option<BoxNode>],
        tabcolsep: Scaled,
        arw: Scaled,
        ncols: usize,
    ) {
        let (has_at, rules) = if i < t.columns.len() {
            (t.columns[i].sep_before.is_some(), t.columns[i].rules_before)
        } else {
            (t.trailing_sep.is_some(), t.trailing_rules)
        };
        if has_at {
            if let Some(b) = sep_boxes.get(i).cloned().flatten() {
                out.push(b.into_hlist());
            }
            return;
        }
        if i > 0 {
            out.push(LNode::kern(tabcolsep));
        }
        for k in 0..rules {
            if k > 0 {
                out.push(LNode::kern(Scaled::pt(2)));
            }
            out.push(LNode::Rule(Rule {
                width: Some(arw),
                height: None,
                depth: None,
            }));
        }
        if i < ncols {
            out.push(LNode::kern(tabcolsep));
        }
    }
}

fn aligned(b: BoxNode, align: ColAlign, w: Scaled) -> BoxNode {
    let fil = Glue::fil();
    match align {
        ColAlign::Left | ColAlign::Para | ColAlign::X => {
            hbox_to(vec![b.into_hlist(), LNode::glue(fil)], w)
        }
        ColAlign::Right => hbox_to(vec![LNode::glue(fil), b.into_hlist()], w),
        ColAlign::Center => hbox_to(vec![LNode::glue(fil), b.into_hlist(), LNode::glue(fil)], w),
    }
}
