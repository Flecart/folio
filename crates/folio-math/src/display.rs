//! Displayed math (SPEC §5.6, §6.5): one formula with its equation number
//! (TeX's `after_math`, TeX: The Program §1199–§1206), and the amsmath
//! display environments' rows (`align`, `flalign`, `alignat`, `gather`,
//! `multline`), following `amsmath.sty`'s `\measure@`, `\calc@shift@align`,
//! `\place@tag`, `\gather@` and `\multline@`.
//!
//! The caller (folio-doc) owns the vertical list: it passes a
//! [`VListBuilder`] whose `prev_depth` is the depth of the line before the
//! display, and the equation numbers as boxes (it formats `(1)` with the
//! document's fonts and counters). [`MathLayout::tags`] and
//! [`MathLayout::align_rows`] report `\tag`, `\notag` and `\label` first so
//! the caller can decide the numbers.

// keep: Variable names follow TeX: The Program and the LaTeX sources.
#![allow(
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::too_many_lines,
    clippy::unused_self,
    clippy::match_on_vec_items
)]

use crate::build::Builder;
use crate::engine::{hpack_nat, hpack_to, measure, Engine};
use crate::mlist::{Field, Item, MList, NoadKind, StyleCode};
use crate::{MathLayout, MathWarning};
use folio_layout::{BoxNode, Glue, GlueKind, Node, NodeList, Order, Scaled, VListBuilder};
use folio_syntax::ast::NodeKind;
use folio_syntax::NodeId;
use std::sync::Arc;

/// `\tag`, `\notag` and `\label` found in a formula or row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TagInfo {
    /// The argument of `\tag{..}` (text-mode nodes).
    pub tag: Option<Vec<NodeId>>,
    /// `\tag*` (no parentheses).
    pub star: bool,
    /// `\notag` or `\nonumber`.
    pub notag: bool,
    /// `\label{..}` keys.
    pub labels: Vec<String>,
}

/// Which side equation numbers go on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TagSide {
    /// `reqno` (the default).
    #[default]
    Right,
    /// `leqno`.
    Left,
}

/// The paragraph context of a display.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayParams {
    /// `\displaywidth` (normally `\linewidth`).
    pub display_width: Scaled,
    /// `\displayindent`.
    pub display_indent: Scaled,
    /// `\predisplaysize`: the width of the line before the display plus 2em
    /// (TeX §1146), or `-\maxdimen` when the display starts a paragraph
    /// with `\noindent` (LaTeX's `\[` in vertical mode makes a line of
    /// `.6\linewidth`).
    pub pre_display_size: Scaled,
    /// `leqno`.
    pub tag_side: TagSide,
}

impl DisplayParams {
    /// A display of width `w` after a full-width line (`\predisplaysize`
    /// beyond the display: the normal, not the short, skips).
    pub fn full(w: Scaled) -> DisplayParams {
        DisplayParams {
            display_width: w,
            display_indent: Scaled::ZERO,
            pre_display_size: Scaled::MAX_DIMEN,
            tag_side: TagSide::Right,
        }
    }
}

/// An amsmath display environment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignKind {
    /// `align`, `align*` (`\start@align\@ne`).
    Align,
    /// `flalign` (`\start@align\tw@`).
    FlAlign,
    /// `alignat{n}` (`\start@align\z@`).
    AlignAt,
    /// `gather`.
    Gather,
    /// `multline`.
    Multline,
    /// The kernel's `eqnarray` (not amsmath's): three fields `rcl`, the middle one in
    /// text style, `2\arraycolsep` apart, centred, a number per row, `\jot` between
    /// rows (SPEC §5.6).
    EqnArray,
}

impl AlignKind {
    /// The kind for an environment name (`align*` → `Align`), if any.
    pub fn from_env(name: &str) -> Option<AlignKind> {
        Some(match name.trim_end_matches('*') {
            "align" => AlignKind::Align,
            "flalign" => AlignKind::FlAlign,
            "alignat" | "xalignat" | "xxalignat" => AlignKind::AlignAt,
            "gather" => AlignKind::Gather,
            "multline" => AlignKind::Multline,
            "eqnarray" => AlignKind::EqnArray,
            _ => return None,
        })
    }
}

/// One row of an amsmath display, as found in the source.
#[derive(Clone, Debug, PartialEq)]
pub struct AlignRow {
    /// The cells (`&`-separated node lists).
    pub cells: Vec<Vec<NodeId>>,
    /// `\tag`/`\notag`/`\label` of the row.
    pub tag: TagInfo,
    /// `\intertext{..}` before this row (text-mode nodes).
    pub intertext: Option<Vec<NodeId>>,
    /// `\\[dim]` after the row.
    pub skip: Scaled,
}

/// The laid-out rows of a display, appended to the caller's vertical list.
#[derive(Clone, Debug, PartialEq)]
pub struct AlignLayout {
    /// Problems found.
    pub warnings: Vec<MathWarning>,
}

/// `\@centering`: `0pt plus 1000pt minus 1000pt`.
fn centering() -> Glue {
    Glue::new(Scaled::ZERO, Scaled::pt(1000), Scaled::pt(1000))
}

fn hfilneg() -> Glue {
    Glue {
        stretch: -Scaled::pt(1),
        stretch_order: Order::Fil,
        ..Glue::ZERO
    }
}

impl MathLayout<'_, '_> {
    /// The `\tag`, `\notag` and `\label` of a formula, without typesetting
    /// it.
    pub fn tags(&self, body: &[NodeId]) -> TagInfo {
        self.mlist(body).1
    }

    /// Typesets a displayed formula with optional equation number `number`
    /// (an hbox such as `(1)`), appending to `v` what TeX's `after_math`
    /// appends (§1199–§1206): `\predisplaypenalty`, the above-display skip
    /// (short or normal, by `\predisplaysize`), the formula box shifted to
    /// its place, the number (on the same line or its own), the
    /// `\postdisplaypenalty` and the below-display skip.
    pub fn display(
        &mut self,
        body: &[NodeId],
        number: Option<BoxNode>,
        dp: &DisplayParams,
        v: &mut VListBuilder,
    ) -> (TagInfo, Vec<MathWarning>) {
        if let Some(split) = self.lone_split(body) {
            return self.display_split(body, split, number, dp, v);
        }
        let f = self.formula_with_display(body, StyleCode::D);
        let warnings = f.warnings.clone();
        let tag = f.tag.clone();
        self.place_display(f.list, number, dp, v);
        (tag, warnings)
    }

    /// The `split` environment if it is all a display holds (besides
    /// `\label`, `\tag`, `\notag` and spaces).
    fn lone_split(&self, body: &[NodeId]) -> Option<NodeId> {
        let mut found = None;
        for &id in body {
            match self.ast.kind(id) {
                NodeKind::Space | NodeKind::Comment(_) => {}
                NodeKind::Command(c)
                    if matches!(self.ast.str(c.name), "label" | "tag" | "notag" | "nonumber") => {}
                NodeKind::Environment(e) if self.ast.str(e.name) == "split" && found.is_none() => {
                    found = Some(id);
                }
                _ => return None,
            }
        }
        found
    }

    /// `equation` holding a `split`: amsmath's `\gather@split` — the split's
    /// rows in a `\vcenter` inside a one-row `gather`, which also places the
    /// equation number (vertically centered with the rows).
    fn display_split(
        &mut self,
        body: &[NodeId],
        split: NodeId,
        number: Option<BoxNode>,
        dp: &DisplayParams,
        v: &mut VListBuilder,
    ) -> (TagInfo, Vec<MathWarning>) {
        let params = *self.params;
        let mut b = Builder::new(self.ast, self.fonts, self.store, self.params);
        b.display = true;
        let tag = {
            let mut t = TagInfo::default();
            let _ = b.list(body);
            std::mem::swap(&mut t, &mut b.tag);
            t
        };
        let NodeKind::Environment(e) = self.ast.kind(split) else {
            return (tag, Vec::new());
        };
        // keep: the split: \ialign{\hfil\strut@$\displaystyle{##}$&$\displaystyle{{}##}$\hfill}
        let mut l = MList::new();
        b.split_array(&e.body, &mut l);
        let mut warnings = std::mem::take(&mut b.warnings);
        // keep: \setboxz@h{$\m@th\displaystyle{##}$}: the field
        let field_list = vec![
            Item::Style(StyleCode::D),
            Item::noad(NoadKind::Ord, Field::MList(l)),
        ];
        let mut e = Engine::new(
            self.fonts,
            self.store,
            self.params,
            self.text.as_deref_mut(),
        );
        let field = hpack_nat(e.mlist_to_hlist(field_list, StyleCode::T, false));
        warnings.append(&mut e.warnings);
        // keep: \calc@shift@gather
        let z = dp.display_width;
        let quad2 = self
            .fonts
            .font(crate::Fam::SY, crate::Size::Text)
            .map_or(Scaled::pt(10), |f| self.store.get(f).quad());
        let mintagsep = Scaled(quad2.0 / 2);
        let tagw = number.as_ref().map_or(Scaled::ZERO, |t| t.width);
        let w0 = field.width;
        let mut eqnshift = z - w0;
        let mut shift_tag = false;
        if tagw > Scaled::ZERO {
            if mintagsep.mul_int(2) + w0 + tagw > z {
                shift_tag = true;
            } else if eqnshift < tagw.mul_int(4) {
                eqnshift -= tagw;
            }
        }
        eqnshift = Scaled(eqnshift.0 / 2).max(Scaled::ZERO);
        let lineht = field.depth;
        let list = vec![
            strut(&params),
            Node::kern(eqnshift),
            field.into_hlist(),
            Node::glue(Glue::fil()),
        ];
        let row_w = measure(&list).0;
        let mut row = hpack_to(list, row_w);
        row.height = row.height.max(params.strut_height);
        row.depth = row.depth.max(params.strut_depth);
        let row = self.row_with_tag(row, z, number, shift_tag, lineht, dp.tag_side, &params);
        // keep: \vcenter\bgroup: \@display@init's first \everycr, the row, \penalty\@eqpen
        let lsl = params.line_skip_limit + params.jot;
        let vb = crate::engine::vpack_nat(vec![
            Node::glue(Glue::fixed(-lsl)),
            Node::glue(Glue::fixed(params.line_skip_limit)),
            row.into_hlist(),
            Node::Penalty(10000),
        ]);
        let ml = vec![Item::noad(
            NoadKind::Vcenter,
            Field::Box(Node::VList(Arc::new(vb))),
        )];
        let mut e = Engine::new(
            self.fonts,
            self.store,
            self.params,
            self.text.as_deref_mut(),
        );
        let hl = e.mlist_to_hlist(ml, StyleCode::D, false);
        warnings.append(&mut e.warnings);
        self.place_display(hl, None, dp, v);
        (tag, warnings)
    }

    /// TeX §1199–§1205 for an hlist `p` and number box `a`.
    fn place_display(
        &self,
        p: NodeList,
        a: Option<BoxNode>,
        dp: &DisplayParams,
        v: &mut VListBuilder,
    ) {
        let params = self.params;
        // keep: TeX §1199: `l` is true only for a display that has a `\leqno` number; without
        // a number (or with leqno as a class option but no tag here) it is false, so the
        // short skips still apply after a short line (SPEC §5.6)
        let l = dp.tag_side == TagSide::Left && a.is_some();
        let quad = self
            .fonts
            .font(crate::Fam::SY, crate::Size::Text)
            .map_or(Scaled::pt(10), |f| self.store.get(f).quad());
        let packed = folio_layout::hpack(
            p.clone(),
            folio_layout::PackSpec::Natural,
            &folio_layout::PackParams::default(),
        );
        let mut b = packed.node;
        let mut w = b.width;
        let z = dp.display_width;
        let s = dp.display_indent;
        let (mut e, q) = match &a {
            Some(a) => (a.width, a.width + quad),
            None => (Scaled::ZERO, Scaled::ZERO),
        };
        if w + q > z {
            // keep: §1201: squeeze
            let (total_shrink, inf_shrink) = shrink_totals(&p);
            if e != Scaled::ZERO && (w - total_shrink + q <= z || inf_shrink) {
                b = folio_layout::hpack(
                    p,
                    folio_layout::PackSpec::Exactly(z - q),
                    &folio_layout::PackParams::default(),
                )
                .node;
            } else {
                e = Scaled::ZERO;
                if w > z {
                    b = folio_layout::hpack(
                        p,
                        folio_layout::PackSpec::Exactly(z),
                        &folio_layout::PackParams::default(),
                    )
                    .node;
                }
            }
            w = b.width;
        }
        // keep: §1202
        let mut d = Scaled(crate::engine::half((z - w).0));
        if e > Scaled::ZERO && d < e.mul_int(2) {
            d = Scaled(crate::engine::half((z - w - e).0));
            if matches!(b.list.first(), Some(Node::Glue(_))) {
                d = Scaled::ZERO;
            }
        }
        // keep: §1203
        v.push(Node::Penalty(params.pre_display_penalty));
        let short = !(d + s <= dp.pre_display_size || l);
        let (g1, g2, k1, k2) = if short {
            (
                params.above_display_short_skip,
                params.below_display_short_skip,
                GlueKind::AboveDisplayShortSkip,
                GlueKind::BelowDisplayShortSkip,
            )
        } else {
            (
                params.above_display_skip,
                params.below_display_skip,
                GlueKind::AboveDisplaySkip,
                GlueKind::BelowDisplaySkip,
            )
        };
        let bs = params.baseline_skip;
        let ls = params.line_skip;
        let lsl = params.line_skip_limit;
        if l && e == Scaled::ZERO {
            if let Some(a) = a.clone() {
                let mut a = a;
                a.shift = s;
                v.append_box(a, bs, ls, lsl);
                v.push(Node::Penalty(10000));
            }
        } else {
            v.push(Node::glue_kind(g1, k1));
        }
        // keep: §1204
        if e != Scaled::ZERO {
            let a = a.clone().unwrap_or_default();
            let r = Node::kern(z - w - e - d);
            let list = if l {
                d = Scaled::ZERO;
                vec![a.into_hlist(), r, b.into_hlist()]
            } else {
                vec![b.into_hlist(), r, a.into_hlist()]
            };
            b = hpack_nat(list);
        }
        b.shift = s + d;
        v.append_box(b, bs, ls, lsl);
        // keep: §1205
        let mut g2 = Some((g2, k2));
        if let Some(a) = a {
            if e == Scaled::ZERO && !l {
                v.push(Node::Penalty(10000));
                let mut a = a;
                a.shift = s + z - a.width;
                v.append_box(a, bs, ls, lsl);
                g2 = None;
            }
        }
        v.push(Node::Penalty(params.post_display_penalty));
        if let Some((g, k)) = g2 {
            v.push(Node::glue_kind(g, k));
        }
    }

    /// The rows of an amsmath display environment body (the `Rows` node of
    /// `align`, `gather`, ...), with each row's `\tag`/`\notag`/`\label` and
    /// `\intertext`.
    pub fn align_rows(&self, body: &[NodeId]) -> Vec<AlignRow> {
        let mut b = Builder::new(self.ast, self.fonts, self.store, self.params);
        let rows = b.all_rows(body);
        let skips = b.row_skips(body);
        let mut out = Vec::new();
        let mut pending_inter: Option<Vec<NodeId>> = None;
        for (ri, cells) in rows.into_iter().enumerate() {
            let mut tag = TagInfo::default();
            let mut kept = Vec::new();
            for cell in cells {
                let mut c = Vec::new();
                for id in cell {
                    match self.ast.kind(id) {
                        NodeKind::Command(cmd) => {
                            let name = self.ast.str(cmd.name);
                            let arg = || {
                                cmd.args
                                    .iter()
                                    .rev()
                                    .find_map(|a| a.nodes())
                                    .map(<[NodeId]>::to_vec)
                                    .unwrap_or_default()
                            };
                            match name {
                                "tag" => {
                                    tag.tag = Some(arg());
                                    tag.star = cmd.args.iter().any(|a| {
                                        a.value == folio_syntax::ast::ArgValue::Bool(true)
                                    });
                                }
                                "notag" | "nonumber" => tag.notag = true,
                                "label" => {
                                    if let Some(t) = self.ast.plain_text(&arg()) {
                                        tag.labels.push(t);
                                    }
                                }
                                "intertext" | "shortintertext" => pending_inter = Some(arg()),
                                _ => c.push(id),
                            }
                        }
                        _ => c.push(id),
                    }
                }
                kept.push(c);
            }
            out.push(AlignRow {
                cells: kept,
                tag,
                intertext: pending_inter.take(),
                skip: skips.get(ri).copied().unwrap_or_default(),
            });
        }
        out
    }

    /// Lays out the rows of an amsmath display (`align`, `flalign`,
    /// `alignat`, `gather`, `multline`) and appends them to `v` with the
    /// display penalties and skips. `numbers[i]` is row `i`'s number box
    /// (already formatted, e.g. `(3)`), or `None`. `intertext` typesets an
    /// `\intertext` paragraph into `v` (it is called between rows).
    pub fn align(
        &mut self,
        kind: AlignKind,
        rows: &[AlignRow],
        numbers: &[Option<BoxNode>],
        dp: &DisplayParams,
        v: &mut VListBuilder,
        intertext: &mut dyn FnMut(&[NodeId], &mut VListBuilder),
    ) -> AlignLayout {
        let mut warnings = Vec::new();
        let params = *self.params;
        // keep: typeset the fields: \setboxz@h{$\displaystyle{##}$} / {{}##}
        let mut fields: Vec<Vec<BoxNode>> = Vec::with_capacity(rows.len());
        for row in rows {
            let mut fs = Vec::new();
            for (k, cell) in row.cells.iter().enumerate() {
                let mut b = Builder::new(self.ast, self.fonts, self.store, self.params);
                b.display = true;
                let inner = b.list(cell);
                warnings.append(&mut b.warnings);
                // keep: eqnarray's middle field is `${##}$`: text style
                let style = if kind == AlignKind::EqnArray && k == 1 {
                    StyleCode::T
                } else {
                    StyleCode::D
                };
                let mut l = vec![Item::Style(style)];
                let odd_col = k % 2 == 1
                    && matches!(
                        kind,
                        AlignKind::Align | AlignKind::FlAlign | AlignKind::AlignAt
                    );
                let content = if odd_col || kind == AlignKind::Multline {
                    let mut x = vec![Item::noad(NoadKind::Ord, Field::MList(Vec::new()))];
                    x.extend(inner);
                    x
                } else {
                    inner
                };
                if kind == AlignKind::Multline {
                    l.extend(content);
                } else {
                    l.push(Item::noad(NoadKind::Ord, crate::build::simplify(content)));
                }
                let mut e = Engine::new(
                    self.fonts,
                    self.store,
                    self.params,
                    self.text.as_deref_mut(),
                );
                let h = e.mlist_to_hlist(l, StyleCode::T, false);
                warnings.append(&mut e.warnings);
                fs.push(hpack_nat(h));
            }
            fields.push(fs);
        }
        let quad2 = self
            .fonts
            .font(crate::Fam::SY, crate::Size::Text)
            .map_or(Scaled::pt(10), |f| self.store.get(f).quad());
        let mintagsep = Scaled(quad2.0 / 2);
        // keep: \spread@equation: \openup\jot
        let bs = Glue::fixed(params.baseline_skip.width + params.jot);
        let ls = Glue::fixed(params.line_skip.width + params.jot);
        let lsl = params.line_skip_limit + params.jot;
        let z = dp.display_width;
        let mut row_boxes: Vec<BoxNode> = Vec::with_capacity(rows.len());
        match kind {
            AlignKind::EqnArray => {
                // keep: \halign to\displaywidth: \tabskip\@centering | \hskip\@centering
                // $\displaystyle##$ | \hskip2\arraycolsep\hfil${##}$\hfil |
                // \hskip2\arraycolsep$\displaystyle##$\hfil \tabskip\@centering |
                // \hb@xt@\z@{\hss##} (the number)
                let sep = Scaled::pt(10);
                let mut colw = [Scaled::ZERO; 3];
                for fs in &fields {
                    for (k, b) in fs.iter().enumerate().take(3) {
                        let w = if k == 0 { b.width } else { b.width + sep };
                        colw[k] = colw[k].max(w);
                    }
                }
                let total: Scaled = colw.iter().copied().sum();
                let side = Scaled(((z - total).0 / 2).max(0));
                for (ri, fs) in fields.iter().enumerate() {
                    let mut list = vec![Node::glue(Glue::fixed(side))];
                    for (k, &w) in colw.iter().enumerate() {
                        let cell = match fs.get(k) {
                            Some(b) => {
                                let fb = b.clone().into_hlist();
                                let l = match k {
                                    0 => vec![Node::glue(Glue::fil()), fb],
                                    1 => vec![
                                        Node::kern(sep),
                                        Node::glue(Glue::fil()),
                                        fb,
                                        Node::glue(Glue::fil()),
                                    ],
                                    _ => vec![Node::kern(sep), fb, Node::glue(Glue::fil())],
                                };
                                hpack_to(l, w)
                            }
                            None => BoxNode {
                                width: w,
                                ..BoxNode::default()
                            },
                        };
                        list.push(cell.into_hlist());
                    }
                    list.push(Node::glue(Glue::fixed(side)));
                    if let Some(t) = numbers.get(ri).cloned().flatten() {
                        list.push(Node::kern(-t.width));
                        list.push(t.into_hlist());
                    }
                    row_boxes.push(hpack_nat(list));
                }
            }
            AlignKind::Gather => {
                for (ri, fs) in fields.iter().enumerate() {
                    let w0 = fs.first().map_or(Scaled::ZERO, |b| b.width);
                    let tagw = numbers
                        .get(ri)
                        .and_then(Option::as_ref)
                        .map_or(Scaled::ZERO, |t| t.width);
                    // keep: \calc@shift@gather (not fleqn)
                    let mut shift_tag = false;
                    let mut eqnshift = z - w0;
                    if tagw > Scaled::ZERO {
                        let dimen = mintagsep.mul_int(2) + w0 + tagw;
                        if dimen > z {
                            shift_tag = true;
                        } else if eqnshift < tagw.mul_int(4) {
                            eqnshift -= tagw;
                        }
                    }
                    eqnshift = Scaled(eqnshift.0 / 2);
                    if dp.tag_side == TagSide::Left {
                        eqnshift = z - w0 - eqnshift;
                    }
                    if eqnshift < Scaled::ZERO {
                        eqnshift = Scaled::ZERO;
                    }
                    let field = fs.first().cloned().unwrap_or_default();
                    let lineht = if dp.tag_side == TagSide::Left {
                        field.height
                    } else {
                        field.depth
                    };
                    let mut list = vec![
                        strut(&params),
                        Node::kern(eqnshift),
                        field.into_hlist(),
                        Node::glue(Glue::fil()),
                    ];
                    let row_w = measure(&list).0;
                    let mut b = hpack_to(std::mem::take(&mut list), row_w);
                    b.height = b.height.max(params.strut_height);
                    b.depth = b.depth.max(params.strut_depth);
                    let tag = numbers.get(ri).cloned().flatten();
                    row_boxes.push(self.row_with_tag(
                        b,
                        z,
                        tag,
                        shift_tag,
                        lineht,
                        dp.tag_side,
                        &params,
                    ));
                }
            }
            AlignKind::Multline => {
                let n = fields.len();
                for (ri, fs) in fields.iter().enumerate() {
                    let field = fs.first().cloned().unwrap_or_default();
                    let gap = Scaled::pt(10);
                    let mut list = vec![Node::glue(Glue::fil()), strut(&params)];
                    let mut inner = Vec::new();
                    if ri == 0 && n > 1 {
                        inner.push(Node::glue(hfilneg()));
                        inner.push(Node::glue(Glue::fixed(gap)));
                    }
                    inner.push(field.into_hlist());
                    if ri + 1 == n {
                        let tag = numbers.get(ri).cloned().flatten();
                        if n > 1 || tag.is_some() {
                            match tag {
                                Some(t) => {
                                    inner.push(Node::glue(Glue::fixed(gap)));
                                    inner.push(t.into_hlist());
                                }
                                None => inner.push(Node::glue(Glue::fixed(gap))),
                            }
                            inner.push(Node::glue(hfilneg()));
                        }
                    }
                    list.extend(inner);
                    list.push(Node::glue(Glue::fil()));
                    let mut b = hpack_to(list, z);
                    b.height = b.height.max(params.strut_height);
                    b.depth = b.depth.max(params.strut_depth);
                    row_boxes.push(b);
                }
            }
            AlignKind::Align | AlignKind::FlAlign | AlignKind::AlignAt => {
                let xat = match kind {
                    AlignKind::AlignAt => 0,
                    AlignKind::Align => 1,
                    _ => 2,
                };
                let mut maxfields = fields.iter().map(Vec::len).max().unwrap_or(0);
                if maxfields % 2 == 1 {
                    maxfields += 1;
                }
                let maxfields = maxfields.max(2);
                let mut colw = vec![Scaled::ZERO; maxfields];
                for fs in &fields {
                    for (k, b) in fs.iter().enumerate() {
                        colw[k] = colw[k].max(b.width);
                    }
                }
                let totwidth: Scaled = colw.iter().copied().sum();
                let dimen = z - totwidth;
                let pairs = (maxfields / 2) as i32;
                let (mut eqnshift, mut alignsep, cntb, mut cnta);
                let minalignsep = if xat == 0 {
                    Scaled::ZERO
                } else {
                    Scaled::pt(10)
                };
                match xat {
                    0 => {
                        alignsep = Scaled::ZERO;
                        cntb = 0;
                        cnta = 2;
                        eqnshift = Scaled(dimen.0 / cnta);
                    }
                    1 => {
                        cntb = pairs - 1;
                        cnta = pairs + 1;
                        eqnshift = Scaled(dimen.0 / cnta);
                        alignsep = eqnshift;
                    }
                    _ => {
                        cntb = pairs - 1;
                        cnta = cntb;
                        eqnshift = Scaled::ZERO;
                        alignsep = if cntb > 0 {
                            Scaled(dimen.0 / cntb)
                        } else {
                            dimen
                        };
                    }
                }
                if alignsep < minalignsep {
                    alignsep = minalignsep;
                    if eqnshift > Scaled::ZERO {
                        eqnshift = Scaled((z - totwidth - alignsep.mul_int(cntb)).0 / 2);
                    }
                }
                if eqnshift < Scaled::ZERO {
                    eqnshift = Scaled::ZERO;
                }
                // keep: \calc@shift@align (tags right, centered: \x@calc@shift@rc)
                let mut shift = vec![false; fields.len()];
                if dp.tag_side == TagSide::Right {
                    for ri in (0..fields.len()).rev() {
                        let tagw = numbers
                            .get(ri)
                            .and_then(Option::as_ref)
                            .map_or(Scaled::ZERO, |t| t.width);
                        if tagw <= Scaled::ZERO {
                            continue;
                        }
                        // keep: \x@rcalc@width over the row's fields
                        let (mut tdb, mut tdc) = (Scaled::ZERO, Scaled::ZERO);
                        let fs = &fields[ri];
                        let mut column = 0usize;
                        for (k, b) in fs.iter().enumerate() {
                            column = k + 1;
                            let a = b.width;
                            if a > Scaled::ZERO {
                                tdc += tdb;
                                if column % 2 == 1 {
                                    tdc += colw[k];
                                    tdb = Scaled::ZERO;
                                } else {
                                    tdc += a;
                                    tdb = colw[k] - a;
                                }
                            } else {
                                tdb += colw[k];
                            }
                        }
                        let mut c_b = cntb;
                        let mut c_a = cnta;
                        let col = ((column as i32) - 1) / 2;
                        if c_b > col {
                            c_a = c_a - c_b + col;
                            c_b = col;
                        }
                        let tdima = tdc + tagw;
                        let mut d = minalignsep.mul_int(c_b) + mintagsep;
                        if xat != 2 {
                            d += mintagsep;
                        }
                        d += tdima;
                        if d > z {
                            shift[ri] = true;
                        } else {
                            let d2 = eqnshift + tdima + alignsep.mul_int(c_b) + tagw;
                            if d2 > z {
                                let mut d3 = z - tdima;
                                if xat == 2 {
                                    d3 -= mintagsep;
                                }
                                d3 = Scaled(d3.0 / c_a.max(1));
                                if d3 < minalignsep {
                                    alignsep = minalignsep;
                                    eqnshift = Scaled((z - tdima - alignsep.mul_int(c_b)).0 / 2);
                                } else {
                                    if d3 < eqnshift {
                                        eqnshift = d3.max(Scaled::ZERO);
                                    }
                                    if d3 < alignsep {
                                        alignsep = d3;
                                    }
                                }
                            }
                        }
                    }
                }
                let _ = &mut cnta;
                // keep: the rows: \tabskip\eqnshift@ | col tabskip0 col tabskip alignsep ...
                // The \omit column holds \kern-\alignsep@ and the tag; when some
                // row has a tag its width makes every row \displaywidth wide.
                let any_tag = numbers.iter().take(fields.len()).any(Option::is_some);
                // keep: \lineht@ is reset after each row; before the first row it holds
                // the deepest field of \measure@'s pass over all rows
                let all_depth = fields
                    .iter()
                    .flat_map(|fs| fs.iter().map(|b| b.depth))
                    .fold(Scaled::ZERO, Scaled::max);
                for (ri, fs) in fields.iter().enumerate() {
                    let mut list = vec![Node::glue(Glue::fixed(eqnshift))];
                    let mut lineht = if ri == 0 { all_depth } else { Scaled::ZERO };
                    for (k, &w) in colw.iter().enumerate().take(maxfields) {
                        let cell = match fs.get(k) {
                            Some(b) => {
                                lineht = lineht.max(b.depth);
                                let fb = b.clone().into_hlist();
                                if k % 2 == 0 {
                                    hpack_to(vec![Node::glue(Glue::fil()), strut(&params), fb], w)
                                } else {
                                    hpack_to(vec![fb, Node::glue(Glue::fil())], w)
                                }
                            }
                            None => BoxNode {
                                width: w,
                                ..BoxNode::default()
                            },
                        };
                        list.push(cell.into_hlist());
                        let tab = if k % 2 == 1 { alignsep } else { Scaled::ZERO };
                        list.push(Node::glue(Glue::fixed(tab)));
                    }
                    // keep: the \omit column: \kern-\alignsep@ + \place@tag
                    list.push(Node::kern(-alignsep));
                    let b = hpack_nat(list);
                    let tag = numbers.get(ri).cloned().flatten();
                    let mut row = b;
                    row.height = row.height.max(params.strut_height);
                    row.depth = row.depth.max(params.strut_depth);
                    row_boxes.push(self.row_with_tag_at(
                        row,
                        if any_tag { z } else { Scaled::ZERO },
                        tag,
                        shift[ri],
                        lineht,
                        dp.tag_side,
                        &params,
                    ));
                }
            }
        }
        // keep: the vertical list: \predisplaypenalty, \abovedisplayskip, the
        // \everycr glue of \@display@init, the rows with \openup'd interline
        // glue and \interdisplaylinepenalty, \postdisplaypenalty, \belowdisplayskip
        v.push(Node::Penalty(params.pre_display_penalty));
        v.push(Node::glue_kind(
            params.above_display_skip,
            GlueKind::AboveDisplaySkip,
        ));
        let (bs, ls, lsl) = if kind == AlignKind::EqnArray {
            (
                params.baseline_skip,
                params.line_skip,
                params.line_skip_limit,
            )
        } else {
            (bs, ls, lsl)
        };
        if kind == AlignKind::EqnArray {
            // keep: `$$\halign`: no \@display@init glue
        } else if kind == AlignKind::Multline {
            // keep: \mmeasure@'s \halign already ran \@display@init's first-row
            // \everycr, so the real one gets \penalty\@eqpen
            v.push(Node::Penalty(10000));
        } else {
            v.push(Node::glue(Glue::fixed(-lsl)));
            v.push(Node::glue(Glue::fixed(params.line_skip_limit)));
        }
        for (ri, mut b) in row_boxes.into_iter().enumerate() {
            if let Some(it) = rows.get(ri).and_then(|r| r.intertext.as_ref()) {
                v.push(Node::Penalty(params.post_display_penalty));
                v.push(Node::glue_kind(
                    params.below_display_skip,
                    GlueKind::BelowDisplaySkip,
                ));
                intertext(it, v);
                v.push(Node::Penalty(params.pre_display_penalty));
                v.push(Node::glue_kind(
                    params.above_display_skip,
                    GlueKind::AboveDisplaySkip,
                ));
            } else if ri > 0 && kind == AlignKind::EqnArray {
                // keep: \@eqncr: \noalign{\penalty\@eqpen\vskip\jot}
                v.push(Node::Penalty(10000));
                v.push(Node::glue(Glue::fixed(params.jot)));
            } else if ri > 0 {
                v.push(Node::Penalty(10000));
            }
            // keep: `\\[dim]` ends the previous row with `\cr\noalign{\vskip dim}`
            // (`\math@cr@@`, the kernel's `\@yeqncr`): glue after the row's
            // penalty that leaves `\prevdepth` alone, so the next row's
            // interline glue still sees the previous row's depth; amsmath's
            // `\math@cr` adds it as `\vskip 0pt` without `[dim]`
            if let Some(skip) = ri.checked_sub(1).and_then(|p| rows.get(p)).map(|r| r.skip) {
                if skip != Scaled::ZERO || kind != AlignKind::EqnArray {
                    v.push(Node::glue(Glue::fixed(skip)));
                }
            }
            b.shift = dp.display_indent;
            v.append_box(b, bs, ls, lsl);
        }
        if kind != AlignKind::EqnArray {
            // keep: the `\math@cr` that ends the body: `\penalty\@eqpen` (from `\everycr`) and
            // `\vskip\z@`; the glue puts the last row's depth into the page total at
            // the `\postdisplaypenalty` break
            v.push(Node::Penalty(10000));
            v.push(Node::glue(Glue::fixed(Scaled::ZERO)));
        }
        v.push(Node::Penalty(params.post_display_penalty));
        v.push(Node::glue_kind(
            params.below_display_skip,
            GlueKind::BelowDisplaySkip,
        ));
        AlignLayout { warnings }
    }

    /// A gather row: the tag `\llap`ped at the right edge (or `\rlap`ped at
    /// the left with leqno), or on its own line below/above (`\shifttag@`).
    #[allow(clippy::too_many_arguments)]
    fn row_with_tag(
        &self,
        field_col: BoxNode,
        z: Scaled,
        tag: Option<BoxNode>,
        shift: bool,
        lineht: Scaled,
        side: TagSide,
        params: &crate::MathParams,
    ) -> BoxNode {
        let w1 = field_col.width;
        let glue_w = z - w1;
        let mut list = vec![field_col.into_hlist(), Node::glue(Glue::fixed(glue_w))];
        if let Some(t) = tag {
            list.push(self.tag_node(t, shift, lineht, side, params));
        }
        let _ = centering();
        let mut b = hpack_to(list, z);
        b.width = z;
        b
    }

    /// An align row: the tag `\llap`ped at the display's right edge.
    #[allow(clippy::too_many_arguments)]
    fn row_with_tag_at(
        &self,
        row: BoxNode,
        z: Scaled,
        tag: Option<BoxNode>,
        shift: bool,
        lineht: Scaled,
        side: TagSide,
        params: &crate::MathParams,
    ) -> BoxNode {
        let w = row.width;
        let (h, d) = (row.height, row.depth);
        let mut list = Vec::new();
        if side == TagSide::Left {
            // keep: leqno: the tag \rlap'ped at the left margin (shifted tags go
            // above the row in amsmath; folio keeps them on the row)
            if let Some(t) = tag.clone() {
                list.push(self.tag_node(t, false, lineht, TagSide::Left, params));
            }
        }
        list.push(row.into_hlist());
        if z != Scaled::ZERO && z != w {
            // keep: the \omit column's width brings the row to \displaywidth, even
            // when the fields stick out
            list.push(Node::kern(z - w));
        }
        if side == TagSide::Right {
            if let Some(t) = tag {
                list.push(self.tag_node(t, shift, lineht, TagSide::Right, params));
            }
        }
        let mut b = hpack_nat(list);
        b.height = b.height.max(h);
        b.depth = b.depth.max(d);
        b
    }

    /// `\llap{\boxz@}` or the shifted `\llap{\vtop{..}}` of `\place@tag`.
    fn tag_node(
        &self,
        t: BoxNode,
        shift: bool,
        lineht: Scaled,
        side: TagSide,
        params: &crate::MathParams,
    ) -> Node {
        // keep: \setboxz@h{\strut@{..tag..}}
        let t = {
            let mut b = hpack_nat(vec![strut(params), t.into_hlist()]);
            b.height = b.height.max(params.strut_height);
            b.depth = b.depth.max(params.strut_depth);
            b
        };
        let tw = t.width;
        let content = if shift {
            // keep: \vtop{\normalbaselines \setbox\@ne\null \dp\@ne\lineht@ \box\@ne \boxz@}
            let mut vb = VListBuilder::new();
            vb.append_box(
                BoxNode {
                    depth: lineht,
                    ..BoxNode::default()
                },
                params.baseline_skip,
                params.line_skip,
                params.line_skip_limit,
            );
            let mut t = t;
            t.shift = Scaled::ZERO;
            vb.append_box(
                t,
                params.baseline_skip,
                params.line_skip,
                params.line_skip_limit,
            );
            let v = crate::engine::vpack_nat(vb.finish());
            let total = v.height + v.depth;
            let mut v = v;
            v.height = Scaled::ZERO;
            v.depth = total;
            v.width = tw;
            Node::VList(Arc::new(v))
        } else {
            t.into_hlist()
        };
        let list = match side {
            TagSide::Right => vec![Node::glue(crate::MathParams::ss_glue()), content],
            TagSide::Left => vec![content, Node::glue(crate::MathParams::ss_glue())],
        };
        Node::HList(Arc::new(hpack_to(list, Scaled::ZERO)))
    }
}

/// `\strut@`: a zero-width box with the strut's height and depth.
fn strut(p: &crate::MathParams) -> Node {
    Node::HList(Arc::new(BoxNode {
        height: p.strut_height,
        depth: p.strut_depth,
        ..BoxNode::default()
    }))
}

/// Total finite shrink of an hlist's glue and whether infinite shrink exists
/// (TeX's `total_shrink` after `hpack`).
fn shrink_totals(p: &[Node]) -> (Scaled, bool) {
    let mut s = Scaled::ZERO;
    let mut inf = false;
    for n in p {
        if let Node::Glue(g) = n {
            if g.spec.shrink_order == Order::Normal {
                s += g.spec.shrink;
            } else if g.spec.shrink != Scaled::ZERO {
                inf = true;
            }
        }
    }
    (s, inf)
}
