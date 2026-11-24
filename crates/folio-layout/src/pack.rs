//! Packaging: `hpack` and `vpack` with badness and glue setting
//! (SPEC §6.1; TeX: The Program §644–§679).

// keep: Variable names follow TeX: The Program (b, d, l, r, pi, ...) so the code
// can be checked against the WEB source section by section.
#![allow(
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::too_many_lines
)]

use crate::glue::{Glue, GlueSet, GlueSign, Order};
use crate::node::{BoxNode, Node, NodeList, Rule};
use crate::scaled::{badness, Scaled, INF_BAD};

/// The target size of a box (TeX's `exactly`/`additional`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackSpec {
    /// Natural size (`additional` 0pt).
    Natural,
    /// `to` the given size.
    Exactly(Scaled),
    /// `spread` by the given amount.
    Additional(Scaled),
}

/// What went wrong when setting a box's glue. The caller turns these into
/// diagnostics; packing itself never fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoxProblem {
    /// Badness > 100 while stretching.
    Underfull {
        /// The badness.
        badness: i32,
    },
    /// Badness ≤ 100 but above the reporting threshold while stretching.
    Loose {
        /// The badness.
        badness: i32,
    },
    /// Shrinking with badness above the reporting threshold.
    Tight {
        /// The badness.
        badness: i32,
    },
    /// The material doesn't fit even with all shrink used.
    Overfull {
        /// How much too wide (or high) the box is.
        excess: Scaled,
    },
}

/// Thresholds for reporting (TeX's `\hbadness`/`\hfuzz`, `\vbadness`/`\vfuzz`)
/// and the `\overfullrule` width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PackParams {
    /// Report boxes with badness above this.
    pub badness: i32,
    /// Ignore overfull boxes up to this much.
    pub fuzz: Scaled,
    /// Width of the rule marking overfull hboxes (0 in LaTeX's final mode).
    pub overfull_rule: Scaled,
}

impl Default for PackParams {
    fn default() -> Self {
        PackParams {
            badness: 1000,
            fuzz: Scaled::from_decimal(0, "1"),
            overfull_rule: Scaled::ZERO,
        }
    }
}

/// The result of packing: the box, its badness and any problem.
#[derive(Clone, Debug, PartialEq)]
pub struct Packed {
    /// The box.
    pub node: BoxNode,
    /// TeX's `last_badness` (1000000 for overfull boxes).
    pub badness: i32,
    /// A problem to report, if any.
    pub problem: Option<BoxProblem>,
}

#[derive(Default)]
struct Totals {
    stretch: [Scaled; 4],
    shrink: [Scaled; 4],
}

impl Totals {
    fn add(&mut self, g: &Glue) {
        self.stretch[g.stretch_order.index()] += g.stretch;
        self.shrink[g.shrink_order.index()] += g.shrink;
    }
    fn top(v: &[Scaled; 4]) -> Order {
        Order::ALL
            .iter()
            .rev()
            .copied()
            .find(|o| v[o.index()] != Scaled::ZERO)
            .unwrap_or(Order::Normal)
    }
}

fn hmeasure(list: &[Node], x: &mut Scaled, h: &mut Scaled, d: &mut Scaled, t: &mut Totals) {
    for node in list {
        match node {
            Node::Glyph(g) => {
                *x += g.width;
                *h = (*h).max(g.height);
                *d = (*d).max(g.depth);
            }
            Node::Ligature(l) => {
                *x += l.glyph.width;
                *h = (*h).max(l.glyph.height);
                *d = (*d).max(l.glyph.depth);
            }
            Node::HList(b) | Node::VList(b) => {
                *x += b.width;
                *h = (*h).max(b.height - b.shift);
                *d = (*d).max(b.depth + b.shift);
            }
            Node::Rule(r) => {
                *x += r.width.unwrap_or_default();
                if let Some(rh) = r.height {
                    *h = (*h).max(rh);
                }
                if let Some(rd) = r.depth {
                    *d = (*d).max(rd);
                }
            }
            Node::Image(i) => {
                *x += i.width;
                *h = (*h).max(i.height);
                *d = (*d).max(i.depth);
            }
            Node::Glue(g) => {
                *x += g.spec.width;
                t.add(&g.spec);
            }
            Node::Kern(k) => *x += k.width,
            Node::Math(m) => *x += m.width,
            Node::Disc(disc) => hmeasure(&disc.replace, x, h, d, t),
            Node::Penalty(_) | Node::Mark(_) | Node::Insert(_) | Node::Whatsit(_) => {}
        }
    }
}

/// Sets the glue of a box whose natural size is `natural` to reach `target`.
fn set_glue(
    natural: Scaled,
    target: Scaled,
    t: &Totals,
    nonempty: bool,
    params: &PackParams,
) -> (GlueSet, i32, Option<BoxProblem>) {
    let x = target - natural;
    if x == Scaled::ZERO {
        return (GlueSet::NATURAL, 0, None);
    }
    if x > Scaled::ZERO {
        let o = Totals::top(&t.stretch);
        let total = t.stretch[o.index()];
        let gs = if total == Scaled::ZERO {
            GlueSet::NATURAL
        } else {
            GlueSet {
                sign: GlueSign::Stretching,
                order: o,
                num: i64::from(x.0),
                den: i64::from(total.0),
            }
        };
        if o == Order::Normal && nonempty {
            let b = badness(x, t.stretch[0]);
            if b > params.badness {
                let problem = if b > 100 {
                    BoxProblem::Underfull { badness: b }
                } else {
                    BoxProblem::Loose { badness: b }
                };
                return (gs, b, Some(problem));
            }
            return (gs, b, None);
        }
        return (gs, 0, None);
    }
    let o = Totals::top(&t.shrink);
    let total = t.shrink[o.index()];
    let mut gs = if total == Scaled::ZERO {
        GlueSet::NATURAL
    } else {
        GlueSet {
            sign: GlueSign::Shrinking,
            order: o,
            num: i64::from(-x.0),
            den: i64::from(total.0),
        }
    };
    if total < -x && o == Order::Normal && nonempty {
        // keep: overfull: use all the shrink (glue ratio 1.0)
        gs = GlueSet {
            sign: GlueSign::Shrinking,
            order: o,
            num: 1,
            den: 1,
        };
        let excess = -x - t.shrink[0];
        let problem = (excess > params.fuzz || params.badness < 100)
            .then_some(BoxProblem::Overfull { excess });
        return (gs, 1_000_000, problem);
    }
    if o == Order::Normal && nonempty {
        let b = badness(-x, t.shrink[0]);
        if b > params.badness {
            return (gs, b, Some(BoxProblem::Tight { badness: b }));
        }
        return (gs, b, None);
    }
    (gs, 0, None)
}

/// Packs a horizontal list into an hbox (TeX's `hpack`, §649).
pub fn hpack(mut list: NodeList, spec: PackSpec, params: &PackParams) -> Packed {
    let (mut x, mut h, mut d) = (Scaled::ZERO, Scaled::ZERO, Scaled::ZERO);
    let mut t = Totals::default();
    hmeasure(&list, &mut x, &mut h, &mut d, &mut t);
    let width = match spec {
        PackSpec::Natural => x,
        PackSpec::Exactly(w) => w,
        PackSpec::Additional(w) => x + w,
    };
    let (glue_set, badness, problem) = set_glue(x, width, &t, !list.is_empty(), params);
    if let Some(BoxProblem::Overfull { excess }) = problem {
        if params.overfull_rule > Scaled::ZERO && excess > params.fuzz {
            list.push(Node::Rule(Rule {
                width: Some(params.overfull_rule),
                height: None,
                depth: None,
            }));
        }
    }
    Packed {
        node: BoxNode {
            width,
            height: h,
            depth: d,
            shift: Scaled::ZERO,
            glue_set,
            list,
        },
        badness,
        problem,
    }
}

/// The natural width, height and depth of a vertical list: those of
/// [`vpack`]`(list, PackSpec::Natural, Scaled::MAX_DIMEN, ..)`, without building the box
/// (so without owning or copying the list).
pub fn vnatural<'a>(list: impl IntoIterator<Item = &'a Node>) -> (Scaled, Scaled, Scaled) {
    vmeasure(list, &mut Totals::default())
}

/// [`vpack`]'s measurement: (width, height, depth) of `list`, its glue in `t`.
fn vmeasure<'a>(
    list: impl IntoIterator<Item = &'a Node>,
    t: &mut Totals,
) -> (Scaled, Scaled, Scaled) {
    let (mut x, mut w, mut d) = (Scaled::ZERO, Scaled::ZERO, Scaled::ZERO);
    for node in list {
        match node {
            Node::HList(b) | Node::VList(b) => {
                x += d + b.height;
                d = b.depth;
                w = w.max(b.width + b.shift);
            }
            Node::Rule(r) => {
                x += d + r.height.unwrap_or_default();
                d = r.depth.unwrap_or_default();
                if let Some(rw) = r.width {
                    w = w.max(rw);
                }
            }
            Node::Image(i) => {
                x += d + i.height;
                d = i.depth;
                w = w.max(i.width);
            }
            Node::Glue(g) => {
                x += d;
                d = Scaled::ZERO;
                x += g.spec.width;
                t.add(&g.spec);
            }
            Node::Kern(k) => {
                x += d + k.width;
                d = Scaled::ZERO;
            }
            // keep: Characters do not belong in vertical lists; TeX would call
            // `confusion`. We ignore them rather than panic.
            _ => {}
        }
    }
    (w, x, d)
}

/// Packs a vertical list into a vbox with depth at most `max_depth`
/// (TeX's `vpackage`, §668).
pub fn vpack(list: NodeList, spec: PackSpec, max_depth: Scaled, params: &PackParams) -> Packed {
    let mut t = Totals::default();
    let (w, mut x, mut d) = vmeasure(&list, &mut t);
    if d > max_depth {
        x += d - max_depth;
        d = max_depth;
    }
    let height = match spec {
        PackSpec::Natural => x,
        PackSpec::Exactly(h) => h,
        PackSpec::Additional(h) => x + h,
    };
    let (glue_set, badness, problem) = set_glue(x, height, &t, !list.is_empty(), params);
    Packed {
        node: BoxNode {
            width: w,
            height,
            depth: d,
            shift: Scaled::ZERO,
            glue_set,
            list,
        },
        badness,
        problem,
    }
}

/// The badness a box would get, without building it (used by tests).
pub fn hbadness_of(list: &[Node], width: Scaled) -> i32 {
    let (mut x, mut h, mut d) = (Scaled::ZERO, Scaled::ZERO, Scaled::ZERO);
    let mut t = Totals::default();
    hmeasure(list, &mut x, &mut h, &mut d, &mut t);
    let params = PackParams {
        badness: INF_BAD,
        ..PackParams::default()
    };
    set_glue(x, width, &t, !list.is_empty(), &params).1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glue::Glue;

    fn space() -> Node {
        Node::glue(Glue::new(Scaled::pt(3), Scaled::pt(2), Scaled::pt(1)))
    }

    // SPEC §6.1: hpack sets glue with TeX's rules.
    #[test]
    fn s6_1_hpack_stretches_finite_glue() {
        let list = vec![
            Node::kern(Scaled::pt(10)),
            space(),
            Node::kern(Scaled::pt(10)),
        ];
        let p = hpack(
            list,
            PackSpec::Exactly(Scaled::pt(25)),
            &PackParams::default(),
        );
        assert_eq!(p.node.glue_set.sign, GlueSign::Stretching);
        assert_eq!(p.badness, 100);
        assert_eq!(p.problem, None);
        assert_eq!(
            p.node
                .glue_set
                .set_width(&Glue::new(Scaled::pt(3), Scaled::pt(2), Scaled::pt(1))),
            Scaled::pt(5)
        );
    }

    #[test]
    fn s6_1_hpack_reports_overfull() {
        let list = vec![
            Node::kern(Scaled::pt(10)),
            space(),
            Node::kern(Scaled::pt(10)),
        ];
        let p = hpack(
            list,
            PackSpec::Exactly(Scaled::pt(20)),
            &PackParams::default(),
        );
        assert_eq!(
            p.problem,
            Some(BoxProblem::Overfull {
                excess: Scaled::pt(2)
            })
        );
        assert_eq!(p.badness, 1_000_000);
    }

    #[test]
    fn s6_1_infinite_glue_wins() {
        let list = vec![space(), Node::glue(Glue::fil())];
        let p = hpack(
            list,
            PackSpec::Exactly(Scaled::pt(100)),
            &PackParams::default(),
        );
        assert_eq!(p.node.glue_set.order, Order::Fil);
        assert_eq!(p.problem, None);
    }

    #[test]
    fn s6_1_vpack_limits_depth() {
        let line = BoxNode {
            width: Scaled::pt(5),
            height: Scaled::pt(7),
            depth: Scaled::pt(3),
            ..BoxNode::default()
        };
        let p = vpack(
            vec![line.into_hlist()],
            PackSpec::Natural,
            Scaled::pt(1),
            &PackParams::default(),
        );
        assert_eq!(p.node.height, Scaled::pt(9));
        assert_eq!(p.node.depth, Scaled::pt(1));
    }
}
