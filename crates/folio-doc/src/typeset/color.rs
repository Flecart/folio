//! Colour in the typesetter (SPEC §5.9, §6.6): `\color` pushes onto the colour stack
//! and the end of its group pops; coloured boxes, table cell backgrounds and the
//! page colour are rules painted under the material.

use super::{Engine, HItem};
use crate::tree::{ColorDecl, Column, Node, Tabular};
use folio_layout::{BoxNode, Color, ColorOp, Node as LNode, NodeList, Rule, Scaled, Whatsit};

/// Group-scoped colour state (part of the typesetter's `State`).
#[derive(Clone, Debug, Default)]
pub(crate) struct ColorState {
    /// Colour pushes made in this group, popped when it ends.
    pub(crate) pushes: u16,
    /// `\rowcolors{start}{odd}{even}` for the following tabulars.
    pub(crate) rowcolors: Option<(u32, Option<Color>, Option<Color>)>,
    /// `\arrayrulecolor`.
    pub(crate) rule: Option<Color>,
    /// `\pagecolor` (only meaningful in the bottom state: it is global).
    pub(crate) page: Option<Color>,
}

/// A colour stack whatsit.
pub(crate) fn op(o: ColorOp) -> LNode {
    LNode::Whatsit(Box::new(Whatsit::Color(o)))
}

/// `Push(c)`, a rule `w × (h + d)` at the current point, `Pop` and a kern back: a
/// background under the material that follows.
pub(crate) fn backdrop(c: Color, w: Scaled, h: Option<Scaled>, d: Option<Scaled>) -> [LNode; 4] {
    [
        op(ColorOp::Push(c)),
        LNode::Rule(Rule {
            width: Some(w),
            height: h,
            depth: d,
        }),
        op(ColorOp::Pop),
        LNode::kern(-w),
    ]
}

/// `list` in black (LaTeX's `\normalcolor` in the head, the foot and floats).
pub(crate) fn normal_color(list: NodeList) -> NodeList {
    if list.is_empty() {
        return list;
    }
    let mut v = Vec::with_capacity(list.len() + 2);
    v.push(op(ColorOp::Push(Color::BLACK)));
    v.extend(list);
    v.push(op(ColorOp::Pop));
    v
}

/// The first colortbl declaration of kind `pick` among the top-level nodes.
fn find_decl(nodes: &[Node], pick: fn(&ColorDecl) -> Option<Color>) -> Option<Color> {
    nodes.iter().rev().find_map(|n| match n {
        Node::Color(d) => pick(d),
        _ => None,
    })
}

impl Engine<'_> {
    fn emit_color(&mut self, o: ColorOp) {
        let w = op(o);
        if let Some(p) = self.cur_par() {
            p.items.push(HItem::Node(w));
        } else {
            self.vpush(w);
        }
    }

    /// A colour declaration in the document tree.
    pub(crate) fn color_decl(&mut self, d: &ColorDecl) {
        match d {
            ColorDecl::Text(c) => {
                self.emit_color(ColorOp::Push(*c));
                let st = self.st_mut();
                st.color.pushes = st.color.pushes.saturating_add(1);
            }
            ColorDecl::Page(c) => {
                if let Some(s) = self.stack.first_mut() {
                    s.color.page = *c;
                }
            }
            ColorDecl::RowColors { start, odd, even } => {
                self.st_mut().color.rowcolors = Some((*start, *odd, *even));
            }
            ColorDecl::ArrayRule(c) => self.st_mut().color.rule = Some(*c),
            // read by the table code
            ColorDecl::Cell(_) | ColorDecl::Row(_) | ColorDecl::Column(_) => {}
        }
    }

    /// Pops the colours pushed in a group that ends.
    pub(crate) fn end_group_colors(&mut self, pushes: u16) {
        for _ in 0..pushes {
            self.emit_color(ColorOp::Pop);
        }
    }

    /// `\colorbox` and `\fcolorbox`.
    pub(crate) fn color_box(&mut self, frame: Option<Color>, bg: Option<Color>, body: &[Node]) {
        let inner = self.hbox_of(body);
        let sep = self.register("fboxsep").map_or(Scaled::pt(3), |g| g.width);
        let rule = if frame.is_some() {
            self.register("fboxrule")
                .map_or(crate::class::pt("0.4"), |g| g.width)
        } else {
            Scaled::ZERO
        };
        let ghost = BoxNode {
            width: inner.width,
            height: inner.height,
            depth: inner.depth,
            ..BoxNode::default()
        };
        // the content placed as inside \fbox, without visible rules
        let content = super::inline::framed(inner, sep + rule, Scaled::ZERO);
        let (w, h, d) = (content.width, content.height, content.depth);
        let mut list = Vec::new();
        if let Some(bg) = bg {
            list.extend(backdrop(bg, w, Some(h), Some(d)));
        }
        if let Some(fc) = frame {
            list.push(op(ColorOp::Push(fc)));
            list.push(super::inline::framed(ghost, sep, rule).into_hlist());
            list.push(op(ColorOp::Pop));
            list.push(LNode::kern(-w));
        }
        list.push(content.into_hlist());
        let b = BoxNode {
            width: w,
            height: h,
            depth: d,
            list,
            ..BoxNode::default()
        };
        self.push_node(b.into_hlist());
        self.push_item(HItem::Sf(1000));
    }

    /// The background of a tabular cell (colortbl): `\cellcolor` in the cell, else
    /// `\rowcolor` in the row's first cell or the `\rowcolors` alternation, else
    /// `\columncolor` in the column's `>{..}`. `row` counts the rows with cells
    /// (1-based).
    pub(crate) fn cell_color(
        &self,
        first: &[Node],
        cell: &[Node],
        col: Option<&Column>,
        row: u32,
    ) -> Option<Color> {
        let cellc = find_decl(cell, |d| match d {
            ColorDecl::Cell(c) => Some(*c),
            _ => None,
        });
        let rowc = || {
            find_decl(first, |d| match d {
                ColorDecl::Row(c) => Some(*c),
                _ => None,
            })
            .or_else(|| {
                let (start, odd, even) = self.st().color.rowcolors?;
                if row < start {
                    return None;
                }
                if row % 2 == 1 {
                    odd
                } else {
                    even
                }
            })
        };
        let colc = || {
            col.and_then(|c| {
                find_decl(&c.before, |d| match d {
                    ColorDecl::Column(c) => Some(*c),
                    _ => None,
                })
            })
        };
        cellc.or_else(rowc).or_else(colc)
    }

    /// Paints the rules of a finished tabular in `\arrayrulecolor` (backgrounds,
    /// which already have their own colour, are left alone).
    pub(crate) fn color_table_rules(&self, list: &mut NodeList) {
        if let Some(c) = self.st().color.rule {
            paint_rules(list, c);
        }
    }

    /// The `\pagecolor` background of a composed page.
    pub(crate) fn page_background(&self, page: &mut folio_layout::PageBox) {
        let Some(c) = self.stack.first().and_then(|s| s.color.page) else {
            return;
        };
        // a zero-size box at the paper's top-left corner holding the paper-size rule
        let bg = BoxNode {
            list: vec![
                LNode::kern(-page.x),
                op(ColorOp::Push(c)),
                LNode::Rule(Rule {
                    width: Some(page.width),
                    height: Some(page.height),
                    depth: Some(Scaled::ZERO),
                }),
                op(ColorOp::Pop),
            ],
            ..BoxNode::default()
        };
        let down = page.height - page.y;
        let mut head = vec![LNode::kern(down), bg.into_hlist(), LNode::kern(-down)];
        head.append(&mut page.content.list);
        page.content.list = head;
    }
}

fn paint_rules(list: &mut NodeList, c: Color) {
    let old = std::mem::take(list);
    let mut prev_push = false;
    for n in old {
        let is_push =
            matches!(&n, LNode::Whatsit(w) if matches!(**w, Whatsit::Color(ColorOp::Push(_))));
        match n {
            LNode::Rule(r) if !prev_push => {
                list.push(op(ColorOp::Push(c)));
                list.push(LNode::Rule(r));
                list.push(op(ColorOp::Pop));
            }
            LNode::HList(mut b) => {
                paint_rules(&mut b.list, c);
                list.push(LNode::HList(b));
            }
            LNode::VList(mut b) => {
                paint_rules(&mut b.list, c);
                list.push(LNode::VList(b));
            }
            other => list.push(other),
        }
        prev_push = is_push;
    }
}

/// Left and right overhangs of a cell background: the `\tabcolsep`s of its
/// boundaries (none at an `@{..}` boundary).
pub(crate) fn overhangs(
    t: &Tabular,
    from: usize,
    to: usize,
    tabcolsep: Scaled,
) -> (Scaled, Scaled) {
    let at = |i: usize| {
        if i < t.columns.len() {
            t.columns[i].sep_before.is_some()
        } else {
            t.trailing_sep.is_some()
        }
    };
    let l = if at(from) { Scaled::ZERO } else { tabcolsep };
    let r = if at(to) { Scaled::ZERO } else { tabcolsep };
    (l, r)
}

/// The background nodes placed at the start of a cell's content: back over the left
/// overhang, the coloured running rule over `l + w + r`, and forward again.
pub(crate) fn cell_backdrop(c: Color, l: Scaled, w: Scaled, r: Scaled) -> [LNode; 5] {
    [
        LNode::kern(-l),
        op(ColorOp::Push(c)),
        LNode::Rule(Rule {
            width: Some(l + w + r),
            height: None,
            depth: None,
        }),
        op(ColorOp::Pop),
        LNode::kern(-(w + r)),
    ]
}
