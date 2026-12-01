//! Knuth–Plass line breaking (SPEC §6.2; TeX: The Program §813–§890).
//!
//! [`break_paragraph`] finds the optimal breakpoints of a horizontal list
//! with TeX's badness, demerits, fitness classes, `\pretolerance` and
//! `\tolerance` passes, `\emergencystretch`, `\looseness`, `\parshape` and
//! hanging indentation, then justifies the lines (`post_line_break`).
//!
//! TeX keeps the widths of the active nodes as *deltas* to save memory. Here
//! the widths come from prefix sums over the list (`Totals`), which gives
//! the same integers; the active list is a `Vec` kept in TeX's order, so
//! ties are resolved exactly as in TeX.
//!
//! Licence: GPL-2.0-or-later, not folio's MIT OR Apache-2.0: its protrusion and
//! expansion parts (`total_pw`, margin kerns, `hpack` with `subst_ex_font`) follow
//! pdftex.web (NOTICE.md, ADR-0003).

// keep: Variable names follow TeX: The Program (b, d, l, r, pi, ...) so the code
// can be checked against the WEB source section by section.
#![allow(
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::too_many_lines
)]

use crate::font::FontStore;
use crate::glue::Glue;
use crate::hyphenate::{hyphenate_paragraph, norm_min, Hyphenator, LangState};
use crate::node::{BoxNode, GlueKind, KernKind, Node, NodeList};
use crate::pack::{hpack, BoxProblem, PackParams, PackSpec};
use crate::scaled::{badness, Scaled, AWFUL_BAD, EJECT_PENALTY, INF_BAD, INF_PENALTY};

/// Paragraph parameters. [`ParParams::latex_article_10pt`] gives the values
/// of LaTeX's `article` class at 10pt.
#[derive(Clone, Debug, PartialEq)]
pub struct ParParams {
    /// `\hsize`.
    pub hsize: Scaled,
    /// `\pretolerance` (negative skips the first pass).
    pub pretolerance: i32,
    /// `\tolerance`.
    pub tolerance: i32,
    /// `\emergencystretch`.
    pub emergency_stretch: Scaled,
    /// `\looseness`.
    pub looseness: i32,
    /// `\linepenalty`.
    pub line_penalty: i32,
    /// `\hyphenpenalty`.
    pub hyphen_penalty: i32,
    /// `\exhyphenpenalty`.
    pub ex_hyphen_penalty: i32,
    /// `\adjdemerits`.
    pub adj_demerits: i32,
    /// `\doublehyphendemerits`.
    pub double_hyphen_demerits: i32,
    /// `\finalhyphendemerits`.
    pub final_hyphen_demerits: i32,
    /// `\leftskip`.
    pub left_skip: Glue,
    /// `\rightskip`.
    pub right_skip: Glue,
    /// `\parfillskip`.
    pub par_fill_skip: Glue,
    /// `\parshape` as (indent, width) pairs; the last applies to all later lines.
    pub par_shape: Vec<(Scaled, Scaled)>,
    /// `\hangindent`.
    pub hang_indent: Scaled,
    /// `\hangafter`.
    pub hang_after: i32,
    /// `\baselineskip`.
    pub baseline_skip: Glue,
    /// `\lineskip`.
    pub line_skip: Glue,
    /// `\lineskiplimit`.
    pub line_skip_limit: Scaled,
    /// `\interlinepenalty`.
    pub inter_line_penalty: i32,
    /// `\clubpenalty`.
    pub club_penalty: i32,
    /// `\widowpenalty`.
    pub widow_penalty: i32,
    /// `\brokenpenalty`.
    pub broken_penalty: i32,
    /// `\language`.
    pub language: u8,
    /// `\lefthyphenmin`.
    pub left_hyphen_min: u8,
    /// `\righthyphenmin`.
    pub right_hyphen_min: u8,
    /// `\uchyph > 0`: hyphenate words that start with a capital.
    pub uc_hyph: bool,
    /// `\hbadness`, `\hfuzz` and `\overfullrule`.
    pub pack: PackParams,
}

impl ParParams {
    /// LaTeX `article` class, 10pt, letterpaper (values printed by pdflatex).
    pub fn latex_article_10pt() -> ParParams {
        ParParams {
            hsize: Scaled::pt(345),
            pretolerance: 100,
            tolerance: 200,
            emergency_stretch: Scaled::ZERO,
            looseness: 0,
            line_penalty: 10,
            hyphen_penalty: 50,
            ex_hyphen_penalty: 50,
            adj_demerits: 10_000,
            double_hyphen_demerits: 10_000,
            final_hyphen_demerits: 5000,
            left_skip: Glue::ZERO,
            right_skip: Glue::ZERO,
            par_fill_skip: Glue::fil(),
            par_shape: Vec::new(),
            hang_indent: Scaled::ZERO,
            hang_after: 1,
            baseline_skip: Glue::fixed(Scaled::pt(12)),
            line_skip: Glue::fixed(Scaled::pt(1)),
            line_skip_limit: Scaled::ZERO,
            inter_line_penalty: 0,
            club_penalty: 150,
            widow_penalty: 150,
            broken_penalty: 100,
            language: 0,
            left_hyphen_min: 2,
            right_hyphen_min: 3,
            uc_hyph: true,
            pack: PackParams::default(),
        }
    }
}

impl Default for ParParams {
    fn default() -> Self {
        ParParams::latex_article_10pt()
    }
}

/// Fitness classes (TeX §817).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Fitness {
    /// Stretching more than the stretchability (badness > 99).
    VeryLoose = 0,
    /// Stretching 0.5–1.0 of the stretchability (badness 13–99).
    Loose = 1,
    /// Badness ≤ 12.
    Decent = 2,
    /// Shrinking 0.5–1.0 of the shrinkability (badness > 12).
    Tight = 3,
}

impl Fitness {
    const ALL: [Fitness; 4] = [
        Fitness::VeryLoose,
        Fitness::Loose,
        Fitness::Decent,
        Fitness::Tight,
    ];
}

/// How a line ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BreakKind {
    /// At glue.
    Glue,
    /// At a penalty.
    Penalty,
    /// At a discretionary (hyphenated).
    Disc,
    /// At a kern or math node.
    Kern,
    /// The end of the paragraph.
    End,
}

/// One justified line.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// The line box (its `shift` is the indentation).
    pub hbox: BoxNode,
    /// Badness from packing the line.
    pub badness: i32,
    /// Fitness class assigned by the line breaker.
    pub fitness: Fitness,
    /// Over/underfull report.
    pub problem: Option<BoxProblem>,
    /// How the line ends.
    pub break_kind: BreakKind,
    /// Material migrated out of the line (inserts and marks), to be placed
    /// after the line in the vertical list.
    pub migrated: NodeList,
    /// The penalty to place after this line in the vertical list.
    pub penalty_after: i32,
}

/// The result of breaking a paragraph.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Paragraph {
    /// The lines, top to bottom.
    pub lines: Vec<Line>,
    /// Which pass succeeded: 1 (pretolerance), 2 (tolerance) or 3
    /// (emergency stretch / final).
    pub pass: u8,
    /// Total demerits of the chosen breaks.
    pub demerits: i64,
    /// Infinite shrinkability was found and made finite (TeX's error).
    pub infinite_shrink: bool,
}

impl Paragraph {
    /// Number of lines.
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// Is the paragraph empty?
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }
}

/// Widths of the material: natural, stretch per order, finite shrink.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Totals {
    width: i64,
    stretch: [i64; 4],
    shrink: i64,
    /// pdfTeX's font stretch and shrink (`active_width[7..8]`, font expansion).
    fstretch: i64,
    fshrink: i64,
}

impl Totals {
    fn add_glue(&mut self, g: &Glue) {
        self.width += i64::from(g.width.0);
        self.stretch[g.stretch_order.index()] += i64::from(g.stretch.0);
        self.shrink += i64::from(g.shrink.0);
    }
    fn plus(mut self, o: &Totals) -> Totals {
        self.width += o.width;
        for k in 0..4 {
            self.stretch[k] += o.stretch[k];
        }
        self.shrink += o.shrink;
        self.fstretch += o.fstretch;
        self.fshrink += o.fshrink;
        self
    }
    fn minus(mut self, o: &Totals) -> Totals {
        self.width -= o.width;
        for k in 0..4 {
            self.stretch[k] -= o.stretch[k];
        }
        self.shrink -= o.shrink;
        self.fstretch -= o.fstretch;
        self.fshrink -= o.fshrink;
        self
    }
}

/// pdfTeX's microtypography switches for one paragraph (SPEC §6.2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MtParams {
    /// `\pdfprotrudechars` (2: protrusion is considered when breaking lines).
    pub protrude_chars: u8,
    /// `\pdfadjustspacing` (2: expansion is considered when breaking lines).
    pub adjust_spacing: u8,
}

/// Widths contributed by a node in a paragraph being broken (§866–§871).
fn node_totals(n: &Node, t: &mut Totals) {
    match n {
        Node::Glue(g) => t.add_glue(&g.spec),
        Node::Disc(d) => {
            for r in &d.replace {
                t.width += i64::from(r.width().0);
            }
        }
        other => t.width += i64::from(other.width().0),
    }
}

/// A breakpoint in the list: index of the break node, or `len` for the end.
type Pos = usize;

#[derive(Clone, Copy, Debug)]
struct Passive {
    cur_break: Pos,
    prev: Option<usize>,
    fitness: Fitness,
    kind: BreakKind,
}

#[derive(Clone, Copy, Debug)]
struct Active {
    passive: Option<usize>,
    line: i32,
    fitness: Fitness,
    hyphenated: bool,
    demerits: i64,
    /// Totals of the material up to the start of the line after this break.
    after: Totals,
    /// Index of the first node of the line after this break.
    start: Pos,
}

/// Line lengths from `\parshape` or `\hangindent` (§847–§850).
#[allow(clippy::struct_field_names)] // keep: `par_shape` is the TeX name
struct Shape<'a> {
    easy_line: i32,
    last_special_line: i32,
    first_width: Scaled,
    second_width: Scaled,
    first_indent: Scaled,
    second_indent: Scaled,
    par_shape: &'a [(Scaled, Scaled)],
}

impl<'a> Shape<'a> {
    fn new(p: &'a ParParams) -> Shape<'a> {
        let mut s = Shape {
            easy_line: 0,
            last_special_line: 0,
            first_width: p.hsize,
            second_width: p.hsize,
            first_indent: Scaled::ZERO,
            second_indent: Scaled::ZERO,
            par_shape: &p.par_shape,
        };
        if let Some(&(indent, width)) = p.par_shape.last() {
            s.last_special_line = p.par_shape.len() as i32 - 1;
            s.second_width = width;
            s.second_indent = indent;
        } else if p.hang_indent != Scaled::ZERO {
            s.last_special_line = p.hang_after.saturating_abs();
            let hang = p.hang_indent.abs();
            let indent = if p.hang_indent >= Scaled::ZERO {
                p.hang_indent
            } else {
                Scaled::ZERO
            };
            if p.hang_after < 0 {
                s.first_width = p.hsize - hang;
                s.first_indent = indent;
            } else {
                s.second_width = p.hsize - hang;
                s.second_indent = indent;
            }
        }
        s.easy_line = if p.looseness == 0 {
            s.last_special_line
        } else {
            i32::MAX
        };
        s
    }

    /// Width and indentation of line `l` (1-based).
    fn line(&self, l: i32) -> (Scaled, Scaled) {
        if l > self.last_special_line {
            (self.second_width, self.second_indent)
        } else if self.par_shape.is_empty() {
            (self.first_width, self.first_indent)
        } else {
            let (i, w) = self.par_shape[(l - 1).max(0) as usize];
            (w, i)
        }
    }
}

struct Breaker<'a> {
    list: &'a [Node],
    fonts: &'a FontStore,
    mt: MtParams,
    /// Expansion step and stretch/shrink limits of the paragraph's fonts.
    lim: Option<(i32, i32, i32)>,
    p: &'a ParParams,
    shape: &'a Shape<'a>,
    prefix: Vec<Totals>,
    background: Totals,
    threshold: i32,
    final_pass: bool,
    active: Vec<Active>,
    passive: Vec<Passive>,
    /// `FOLIO_DBG_PARS`: print feasible breaks like `\tracingparagraphs=1`.
    trace: bool,
}

/// The text of `list[from..to]` for traces: characters, `-` for discretionaries, ` ` for glue.
fn trace_text(list: &[Node], from: usize, to: usize) -> String {
    let mut s = String::new();
    for n in &list[from.min(list.len())..to.min(list.len())] {
        match n {
            Node::Glyph(g) => s.push(char::from_u32(u32::from(g.ch)).unwrap_or('?')),
            Node::Ligature(l) => {
                for c in &l.orig {
                    s.push(char::from_u32(u32::from(*c)).unwrap_or('?'));
                }
            }
            Node::Glue(_) => s.push(' '),
            Node::Disc(_) => s.push('-'),
            _ => {}
        }
    }
    s
}

impl Breaker<'_> {
    /// Totals of the material that remains at the start of the line after a
    /// break at `pos` (TeX's `break_width` computation, §837–§843).
    fn after_break(&self, pos: Pos) -> Totals {
        let n = self.list.len();
        let skip = |mut s: usize| {
            while s < n {
                match &self.list[s] {
                    Node::Glue(_) | Node::Penalty(_) | Node::Math(_) => {}
                    Node::Kern(k) if k.kind == KernKind::Explicit => {}
                    _ => break,
                }
                s += 1;
            }
            s
        };
        if pos >= n {
            return self.prefix[n];
        }
        match &self.list[pos] {
            Node::Disc(d) => {
                if d.post.is_empty() {
                    self.prefix[skip(pos + 1)]
                } else {
                    let post: i64 = d.post.iter().map(|x| i64::from(x.width().0)).sum();
                    let mut t = self.prefix[pos + 1];
                    t.width -= post;
                    if self.mt.adjust_spacing > 1 {
                        let (s, h) = crate::microtype::list_ex(self.fonts, &d.post);
                        t.fstretch -= s;
                        t.fshrink -= h;
                    }
                    t
                }
            }
            _ => self.prefix[skip(pos)],
        }
    }

    /// The first node of the line after a break at `pos` (TeX §879's pruning).
    fn line_start(&self, pos: Pos) -> Pos {
        let n = self.list.len();
        if pos >= n {
            return n;
        }
        let mut s = pos + 1;
        if let Node::Disc(d) = &self.list[pos] {
            if !d.post.is_empty() {
                return pos + 1;
            }
        }
        while s < n {
            match &self.list[s] {
                Node::Glue(_) | Node::Penalty(_) | Node::Math(_) => {}
                Node::Kern(k) if k.kind == KernKind::Explicit => {}
                _ => break,
            }
            s += 1;
        }
        s
    }

    /// pdfTeX's `total_pw`: the protrusion of the line from `start` to a break at `pos`.
    fn total_pw(&self, start: Pos, pos: Pos) -> i64 {
        let list = self.list;
        let n = list.len();
        let left = crate::microtype::protchar_left(list, start, pos.min(n));
        let right = match list.get(pos) {
            Some(Node::Disc(d)) if !d.pre.is_empty() => d.pre.last(),
            _ => crate::microtype::protchar_right(list, start, pos.min(n)),
        };
        i64::from(crate::microtype::char_pw(self.fonts, left, 0))
            + i64::from(crate::microtype::char_pw(self.fonts, right, 1))
    }

    /// TeX's `try_break` (§829).
    #[allow(clippy::too_many_lines)]
    fn try_break(&mut self, pi: i32, hyphenated: bool, pos: Pos, kind: BreakKind, before: Totals) {
        let mut pi = pi;
        if pi.abs() >= INF_PENALTY {
            if pi > 0 {
                return;
            }
            pi = EJECT_PENALTY;
        }
        let p = self.p;
        let at_end = kind == BreakKind::End;
        let mut no_break_yet = true;
        let mut break_after = Totals::default();
        let mut old_l: i32 = 0;
        let mut line_width = Scaled::ZERO;
        let mut minimal = [i64::from(AWFUL_BAD); 4];
        let mut best_place: [Option<usize>; 4] = [None; 4];
        let mut best_line = [0i32; 4];
        let mut minimum = i64::from(AWFUL_BAD);
        let old = std::mem::take(&mut self.active);
        let count = old.len();
        let mut new: Vec<Active> = Vec::with_capacity(count + 4);
        let cur_width = self.background.plus(&before);
        let mut idx = 0usize;
        loop {
            let r = old.get(idx).copied();
            let l = r.map_or(i32::MAX, |r| r.line);
            if l > old_l {
                if minimum < i64::from(AWFUL_BAD) && (old_l != self.shape.easy_line || r.is_none())
                {
                    // keep: §836: create new active nodes for the best feasible breaks
                    if no_break_yet {
                        no_break_yet = false;
                        break_after = self.after_break(pos);
                    }
                    let adj = i64::from(p.adj_demerits.saturating_abs());
                    minimum = if adj >= i64::from(AWFUL_BAD) - minimum {
                        i64::from(AWFUL_BAD) - 1
                    } else {
                        minimum + adj
                    };
                    for f in Fitness::ALL {
                        let fi = f as usize;
                        if minimal[fi] <= minimum {
                            if self.trace {
                                eprintln!(
                                    "@@{}: line {}.{}{} t={} -> @@{}",
                                    self.passive.len() + 1,
                                    best_line[fi],
                                    fi,
                                    if hyphenated { "-" } else { "" },
                                    minimal[fi],
                                    best_place[fi].map_or(0, |k| k + 1)
                                );
                            }
                            self.passive.push(Passive {
                                cur_break: pos,
                                prev: best_place[fi],
                                fitness: f,
                                kind,
                            });
                            new.push(Active {
                                passive: Some(self.passive.len() - 1),
                                line: best_line[fi] + 1,
                                fitness: f,
                                hyphenated,
                                demerits: minimal[fi],
                                after: break_after,
                                start: self.line_start(pos),
                            });
                        }
                        minimal[fi] = i64::from(AWFUL_BAD);
                    }
                    minimum = i64::from(AWFUL_BAD);
                }
                let Some(_) = r else { break };
                // keep: §850: compute the new line width
                if l > self.shape.easy_line {
                    line_width = self.shape.second_width;
                    old_l = i32::MAX - 1;
                } else {
                    old_l = l;
                    line_width = self.shape.line(l).0;
                }
            }
            let Some(r) = r else { break };
            idx += 1;
            // keep: §851: consider the demerits for a line from r to cur_p
            let cur = cur_width.minus(&r.after);
            let mut shortfall = i64::from(line_width.0) - cur.width;
            // keep: pdfTeX: protrusion widens the line, expansion absorbs the shortfall
            if self.mt.protrude_chars > 1 {
                shortfall += self.total_pw(r.start, pos);
            }
            if self.mt.adjust_spacing > 1 && shortfall != 0 {
                if let Some((step, smax, hmax)) = self.lim {
                    if shortfall > 0 && cur.fstretch > 0 {
                        shortfall = if cur.fstretch > shortfall {
                            cur.fstretch / i64::from((smax / step).max(1)) / 2
                        } else {
                            shortfall - cur.fstretch
                        };
                    } else if shortfall < 0 && cur.fshrink > 0 {
                        shortfall = if cur.fshrink > -shortfall {
                            -(cur.fshrink / i64::from((hmax / step).max(1))) / 2
                        } else {
                            shortfall + cur.fshrink
                        };
                    }
                }
            }
            if self.trace {
                eprintln!(
                    "   line @@{} ...{} w={} st={} sh={} fst={} fsh={} pw={} short={}",
                    r.passive.map_or(0, |k| k + 1),
                    trace_text(self.list, pos.saturating_sub(12), pos),
                    cur.width,
                    cur.stretch[0],
                    cur.shrink,
                    cur.fstretch,
                    cur.fshrink,
                    if self.mt.protrude_chars > 1 {
                        self.total_pw(r.start, pos)
                    } else {
                        0
                    },
                    shortfall
                );
            }
            let (b, fit) = if shortfall > 0 {
                if cur.stretch[1] != 0 || cur.stretch[2] != 0 || cur.stretch[3] != 0 {
                    (0, Fitness::Decent)
                } else if shortfall > 7_230_584 && cur.stretch[0] < 1_663_497 {
                    (INF_BAD, Fitness::VeryLoose)
                } else {
                    let b = badness(clamp_scaled(shortfall), clamp_scaled(cur.stretch[0]));
                    let f = if b > 99 {
                        Fitness::VeryLoose
                    } else if b > 12 {
                        Fitness::Loose
                    } else {
                        Fitness::Decent
                    };
                    (b, f)
                }
            } else {
                let b = if -shortfall > cur.shrink {
                    INF_BAD + 1
                } else {
                    badness(clamp_scaled(-shortfall), clamp_scaled(cur.shrink))
                };
                (
                    b,
                    if b > 12 {
                        Fitness::Tight
                    } else {
                        Fitness::Decent
                    },
                )
            };
            let mut artificial = false;
            let stays_active;
            if b > INF_BAD || pi == EJECT_PENALTY {
                // keep: §854: prepare to deactivate node r
                if self.final_pass
                    && minimum == i64::from(AWFUL_BAD)
                    && idx == count
                    && new.is_empty()
                {
                    artificial = true;
                } else if b > self.threshold {
                    continue; // keep: deactivate
                }
                stays_active = false;
            } else {
                if b > self.threshold {
                    new.push(r);
                    continue;
                }
                stays_active = true;
            }
            // keep: §855: record a new feasible break
            let mut d: i64 = if artificial {
                0
            } else {
                let mut d = i64::from(p.line_penalty) + i64::from(b);
                d = if d.abs() >= 10_000 {
                    100_000_000
                } else {
                    d * d
                };
                if pi != 0 {
                    let pp = i64::from(pi) * i64::from(pi);
                    if pi > 0 {
                        d += pp;
                    } else if pi > EJECT_PENALTY {
                        d -= pp;
                    }
                }
                if hyphenated && r.hyphenated {
                    d += i64::from(if at_end {
                        p.final_hyphen_demerits
                    } else {
                        p.double_hyphen_demerits
                    });
                }
                if (fit as i32 - r.fitness as i32).abs() > 1 {
                    d += i64::from(p.adj_demerits);
                }
                d
            };
            d += r.demerits;
            if self.trace {
                let from = pos.saturating_sub(40);
                eprintln!(
                    "@ via @@{} b={} p={} d={} fit={} ...{}",
                    r.passive.map_or(0, |k| k + 1),
                    if artificial {
                        "*".to_string()
                    } else {
                        b.to_string()
                    },
                    pi,
                    d - r.demerits,
                    fit as u8,
                    trace_text(self.list, from, pos)
                );
            }
            let fi = fit as usize;
            if d <= minimal[fi] {
                minimal[fi] = d;
                best_place[fi] = r.passive;
                best_line[fi] = l;
                if d < minimum {
                    minimum = d;
                }
            }
            if stays_active {
                new.push(r);
            }
        }
        self.active = new;
    }

    /// Runs one pass; returns the chosen active node if the pass succeeded.
    fn run(&mut self) -> Option<Active> {
        let list = self.list;
        let n = list.len();
        self.active = vec![Active {
            passive: None,
            line: 1,
            fitness: Fitness::Decent,
            hyphenated: false,
            demerits: 0,
            after: Totals::default(),
            start: 0,
        }];
        let mut auto_breaking = true;
        let mut prev: usize = 0;
        let mut i = 0usize;
        while i < n && !self.active.is_empty() {
            let before = self.prefix[i];
            match &list[i] {
                Node::Glue(_) => {
                    if auto_breaking {
                        let pv = &list[prev];
                        let legal = pv.is_char()
                            || (i != prev && pv.is_non_discardable())
                            || matches!(pv, Node::Kern(k) if k.kind != KernKind::Explicit && i != prev);
                        if legal {
                            self.try_break(0, false, i, BreakKind::Glue, before);
                        }
                    }
                }
                Node::Kern(k) => {
                    if k.kind == KernKind::Explicit
                        && auto_breaking
                        && matches!(list.get(i + 1), Some(Node::Glue(_)))
                    {
                        self.try_break(0, false, i, BreakKind::Kern, before);
                    }
                }
                Node::Math(m) => {
                    auto_breaking = m.after;
                    if auto_breaking && matches!(list.get(i + 1), Some(Node::Glue(_))) {
                        self.try_break(0, false, i, BreakKind::Kern, before);
                    }
                }
                Node::Disc(d) => {
                    let pre: i64 = d.pre.iter().map(|x| i64::from(x.width().0)).sum();
                    let mut b = before;
                    b.width += pre;
                    if self.mt.adjust_spacing > 1 {
                        let (s, h) = crate::microtype::list_ex(self.fonts, &d.pre);
                        b.fstretch += s;
                        b.fshrink += h;
                    }
                    let pi = if d.pre.is_empty() {
                        self.p.ex_hyphen_penalty
                    } else {
                        self.p.hyphen_penalty
                    };
                    self.try_break(pi, true, i, BreakKind::Disc, b);
                }
                Node::Penalty(pen) => self.try_break(*pen, false, i, BreakKind::Penalty, before),
                _ => {}
            }
            prev = i;
            i += 1;
        }
        if i < n || self.active.is_empty() {
            return None;
        }
        // keep: §873: try the final line break at the end of the paragraph
        self.try_break(EJECT_PENALTY, true, n, BreakKind::End, self.prefix[n]);
        let best = self
            .active
            .iter()
            .copied()
            .fold(None::<Active>, |best, a| match best {
                Some(b) if b.demerits <= a.demerits => Some(b),
                _ => Some(a),
            })?;
        if self.p.looseness == 0 {
            return Some(best);
        }
        // keep: §875: find the best active node for the desired looseness
        let mut best = best;
        let best_line = best.line;
        let mut actual: i32 = 0;
        for &r in &self.active {
            let diff = r.line - best_line;
            if (diff < actual && self.p.looseness <= diff)
                || (diff > actual && self.p.looseness >= diff)
            {
                best = r;
                actual = diff;
            } else if diff == actual && r.demerits < best.demerits {
                best = r;
            }
        }
        if actual == self.p.looseness || self.final_pass {
            Some(best)
        } else {
            None
        }
    }
}

fn clamp_scaled(v: i64) -> Scaled {
    Scaled(v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32)
}

/// Breaks a horizontal list into lines (TeX's `line_break`).
///
/// `list` is the paragraph as built by [`crate::HListBuilder`] (with the
/// indentation box, if any). The final space is removed and `\parfillskip`
/// appended here. `hyph` enables hyphenation in the second pass.
pub fn break_paragraph(
    list: NodeList,
    p: &ParParams,
    fonts: &FontStore,
    hyph: Option<&Hyphenator>,
) -> Paragraph {
    break_impl(list, p, MtParams::default(), Fonts::Ro(fonts), hyph)
}

enum Fonts<'a> {
    Ro(&'a FontStore),
    Rw(&'a mut FontStore),
}

/// [`break_paragraph`] with pdfTeX's character protrusion and font expansion
/// (SPEC §6.2): `mt` gives `\pdfprotrudechars` and `\pdfadjustspacing`; fonts carry
/// their codes and limits ([`crate::Font::mt`]). Expanded fonts are added to `fonts`.
pub fn break_paragraph_mt(
    list: NodeList,
    p: &ParParams,
    mt: MtParams,
    fonts: &mut FontStore,
    hyph: Option<&Hyphenator>,
) -> Paragraph {
    if mt == MtParams::default() {
        return break_paragraph(list, p, fonts, hyph);
    }
    break_impl(list, p, mt, Fonts::Rw(fonts), hyph)
}

fn break_impl(
    list: NodeList,
    p: &ParParams,
    mt: MtParams,
    mut fonts_arg: Fonts<'_>,
    hyph: Option<&Hyphenator>,
) -> Paragraph {
    let mut list = list;
    if list.is_empty() {
        return Paragraph::default();
    }
    // keep: §816: remove a final glue, forbid a break before \parfillskip
    if let Some(last) = list.last_mut() {
        if matches!(last, Node::Glue(_)) {
            *last = Node::Penalty(INF_PENALTY);
        } else {
            list.push(Node::Penalty(INF_PENALTY));
        }
    }
    list.push(Node::glue_kind(p.par_fill_skip, GlueKind::ParFillSkip));
    // keep: §826: infinite shrinkability is made finite
    let mut infinite_shrink = false;
    for n in &mut list {
        if let Node::Glue(g) = n {
            infinite_shrink |= g.spec.make_shrink_finite();
        }
    }
    let mut left_skip = p.left_skip;
    let mut right_skip = p.right_skip;
    infinite_shrink |= left_skip.make_shrink_finite();
    infinite_shrink |= right_skip.make_shrink_finite();
    let mut background = Totals::default();
    background.add_glue(&left_skip);
    background.add_glue(&right_skip);
    let shape = Shape::new(p);
    let init = LangState {
        lang: p.language,
        l_hyf: norm_min(p.left_hyphen_min),
        r_hyf: norm_min(p.right_hyphen_min),
    };

    let (mut threshold, mut second_pass, mut final_pass) = if p.pretolerance >= 0 {
        (p.pretolerance, false, false)
    } else {
        (p.tolerance, true, p.emergency_stretch <= Scaled::ZERO)
    };
    let mut hyphenated = false;
    let mut pass = if second_pass { 2 } else { 1 };
    loop {
        let fonts: &FontStore = match &fonts_arg {
            Fonts::Ro(f) => f,
            Fonts::Rw(f) => f,
        };
        threshold = threshold.min(INF_BAD);
        if second_pass && !hyphenated {
            if let Some(h) = hyph {
                hyphenate_paragraph(&mut list, fonts, h, init, p.uc_hyph);
            }
            hyphenated = true;
        }
        let mut prefix = Vec::with_capacity(list.len() + 1);
        let mut t = Totals::default();
        let ex = if mt.adjust_spacing > 1 {
            crate::microtype::flat_ex(fonts, &list)
        } else {
            Vec::new()
        };
        for (i, node) in list.iter().enumerate() {
            prefix.push(t);
            node_totals(node, &mut t);
            if let Some(&(s, h)) = ex.get(i) {
                t.fstretch += s;
                t.fshrink += h;
            }
        }
        prefix.push(t);
        let lim = if mt.adjust_spacing > 0 {
            crate::microtype::limits(fonts, &list)
        } else {
            None
        };
        let mut br = Breaker {
            list: &list,
            fonts,
            mt,
            lim,
            p,
            shape: &shape,
            prefix,
            background,
            threshold,
            final_pass,
            active: Vec::new(),
            passive: Vec::new(),
            trace: crate::debug_var("FOLIO_DBG_PARS"),
        };
        if br.trace {
            eprintln!(
                "@pass{pass} hsize={} threshold={threshold} {}",
                p.hsize,
                trace_text(&list, 0, 60)
            );
        }
        if let Some(best) = br.run() {
            let mut breaks = Vec::new();
            let mut q = best.passive;
            while let Some(k) = q {
                breaks.push(br.passive[k]);
                q = br.passive[k].prev;
            }
            breaks.reverse();
            let demerits = best.demerits;
            let mut para = post_line_break(
                list,
                &breaks,
                p,
                &shape,
                left_skip,
                right_skip,
                mt,
                match &mut fonts_arg {
                    Fonts::Rw(f) => Some(&mut **f),
                    Fonts::Ro(_) => None,
                },
            );
            para.pass = pass;
            para.demerits = demerits;
            para.infinite_shrink = infinite_shrink;
            return para;
        }
        if final_pass {
            // keep: Cannot happen (the final pass always keeps an active node),
            // but never loop forever: set everything on one line.
            let brk = Passive {
                cur_break: list.len(),
                prev: None,
                fitness: Fitness::Decent,
                kind: BreakKind::End,
            };
            let mut para = post_line_break(
                list,
                &[brk],
                p,
                &shape,
                left_skip,
                right_skip,
                mt,
                match &mut fonts_arg {
                    Fonts::Rw(f) => Some(&mut **f),
                    Fonts::Ro(_) => None,
                },
            );
            para.pass = 3;
            para.infinite_shrink = infinite_shrink;
            return para;
        }
        if second_pass {
            background.stretch[0] += i64::from(p.emergency_stretch.0);
            final_pass = true;
        } else {
            threshold = p.tolerance;
            second_pass = true;
            final_pass = p.emergency_stretch <= Scaled::ZERO;
        }
        pass += 1;
    }
}

/// Splits the list at the chosen breaks and packs the lines (§877–§890).
#[allow(clippy::too_many_arguments)]
fn post_line_break(
    list: NodeList,
    breaks: &[Passive],
    p: &ParParams,
    shape: &Shape<'_>,
    left_skip: Glue,
    right_skip: Glue,
    mt: MtParams,
    mut fonts: Option<&mut FontStore>,
) -> Paragraph {
    let best_line = breaks.len() as i32 + 1;
    let mut lines = Vec::with_capacity(breaks.len());
    let mut nodes: Vec<Option<Node>> = list.into_iter().map(Some).collect();
    let n = nodes.len();
    let mut start = 0usize;
    let mut carry: NodeList = Vec::new();
    let mut cur_line: i32 = 1;
    let mut prev_end = 0usize;
    for (bi, brk) in breaks.iter().enumerate() {
        let pos = brk.cur_break;
        let mut line: NodeList = std::mem::take(&mut carry);
        let mut disc_break = false;
        let mut next_start;
        let mut post_disc_break = false;
        let take_range =
            |nodes: &mut Vec<Option<Node>>, from: usize, to: usize, line: &mut NodeList| {
                for slot in nodes.iter_mut().take(to).skip(from) {
                    if let Some(x) = slot.take() {
                        line.push(x);
                    }
                }
            };
        if pos >= n {
            take_range(&mut nodes, start, n, &mut line);
            line.push(Node::glue_kind(right_skip, GlueKind::RightSkip));
            next_start = n;
        } else {
            take_range(&mut nodes, start, pos, &mut line);
            match nodes[pos].take() {
                Some(Node::Glue(_)) => {
                    line.push(Node::glue_kind(right_skip, GlueKind::RightSkip));
                }
                Some(Node::Disc(d)) => {
                    let d = *d;
                    line.extend(d.pre);
                    if !d.post.is_empty() {
                        carry = d.post;
                        post_disc_break = true;
                    }
                    disc_break = true;
                    line.push(Node::glue_kind(right_skip, GlueKind::RightSkip));
                }
                Some(Node::Kern(mut k)) => {
                    k.width = Scaled::ZERO;
                    line.push(Node::Kern(k));
                    line.push(Node::glue_kind(right_skip, GlueKind::RightSkip));
                }
                Some(Node::Math(mut m)) => {
                    m.width = Scaled::ZERO;
                    line.push(Node::Math(m));
                    line.push(Node::glue_kind(right_skip, GlueKind::RightSkip));
                }
                Some(other) => {
                    line.push(other);
                    line.push(Node::glue_kind(right_skip, GlueKind::RightSkip));
                }
                None => line.push(Node::glue_kind(right_skip, GlueKind::RightSkip)),
            }
            next_start = pos + 1;
        }
        if !left_skip.is_zero() {
            line.insert(0, Node::glue_kind(left_skip, GlueKind::LeftSkip));
        }
        // keep: §889: justify; inserts and marks migrate to the vertical list
        let (width, indent) = shape.line(cur_line);
        let mut migrated = Vec::new();
        line.retain(|x| {
            if matches!(x, Node::Insert(_) | Node::Mark(_)) {
                migrated.push(x.clone());
                false
            } else {
                true
            }
        });
        if let Some(fs) = fonts.as_deref_mut() {
            line = microtype_line(line, width, mt, fs);
        }
        // keep: the line is kept until the page is written: no spare capacity
        line.shrink_to_fit();
        let packed = hpack(line, PackSpec::Exactly(width), &p.pack);
        let mut hbox = packed.node;
        hbox.shift = indent;
        // keep: §890: penalties between lines
        let mut pen = 0;
        if cur_line + 1 != best_line {
            pen = p.inter_line_penalty;
            if cur_line == 1 {
                pen += p.club_penalty;
            }
            if cur_line + 2 == best_line {
                pen += p.widow_penalty;
            }
            if disc_break {
                pen += p.broken_penalty;
            }
        }
        lines.push(Line {
            hbox,
            badness: packed.badness,
            fitness: brk.fitness,
            problem: packed.problem,
            break_kind: brk.kind,
            migrated,
            penalty_after: pen,
        });
        cur_line += 1;
        // keep: §879: prune unwanted nodes at the beginning of the next line
        if bi + 1 < breaks.len() && !post_disc_break {
            let next_break = breaks[bi + 1].cur_break;
            while next_start < n && next_start != next_break {
                let discard = match &nodes[next_start] {
                    Some(Node::Glue(_) | Node::Penalty(_) | Node::Math(_)) => true,
                    Some(Node::Kern(k)) => k.kind == KernKind::Explicit,
                    _ => false,
                };
                if !discard {
                    break;
                }
                nodes[next_start] = None;
                next_start += 1;
            }
        }
        start = next_start;
        prev_end = pos;
    }
    let _ = prev_end;
    Paragraph {
        lines,
        pass: 0,
        demerits: 0,
        infinite_shrink: false,
    }
}

/// pdfTeX's margin kerns (§887 with `pdf_protrude_chars > 0`) and `hpack` with
/// `cal_expand_ratio`/`subst_ex_font` (`pdf_adjust_spacing > 0`) for one line.
fn microtype_line(
    mut line: NodeList,
    width: Scaled,
    mt: MtParams,
    fonts: &mut FontStore,
) -> NodeList {
    use crate::microtype as m;
    if mt.protrude_chars > 0 {
        // keep: the line is [leftskip] .. [rightskip]: protrusion candidates inside
        let n = line.len();
        let end = if matches!(line.last(), Some(Node::Glue(g)) if g.kind == GlueKind::RightSkip) {
            n - 1
        } else {
            n
        };
        let start = usize::from(
            matches!(line.first(), Some(Node::Glue(g)) if g.kind == GlueKind::LeftSkip),
        );
        // keep: the margin kerns go beside the top-level node that holds the character
        let right =
            m::prot_right(&line, start, end).map(|(k, c)| (k, m::char_pw(fonts, Some(c), 1)));
        if let Some((r, w)) = right.filter(|x| x.1 != 0) {
            line.insert(
                r + 1,
                Node::Kern(crate::node::Kern {
                    width: -Scaled(w),
                    kind: KernKind::Explicit,
                }),
            );
        }
        let left = m::prot_left(&line, start, end).map(|(k, c)| (k, m::char_pw(fonts, Some(c), 0)));
        if let Some((l, w)) = left.filter(|x| x.1 != 0) {
            line.insert(
                l,
                Node::Kern(crate::node::Kern {
                    width: -Scaled(w),
                    kind: KernKind::Explicit,
                }),
            );
        }
    }
    if mt.adjust_spacing == 0 {
        return line;
    }
    // keep: hpack(.., cal_expand_ratio): natural width, glue, font stretch/shrink
    let mut x: i64 = 0;
    let mut st = [0i64; 4];
    let mut sh = [0i64; 4];
    let (mut fst, mut fsh) = (0i64, 0i64);
    let ex = m::flat_ex(fonts, &line);
    for (i, nd) in line.iter().enumerate() {
        if let Node::Glue(g) = nd {
            x += i64::from(g.spec.width.0);
            st[g.spec.stretch_order.index()] += i64::from(g.spec.stretch.0);
            sh[g.spec.shrink_order.index()] += i64::from(g.spec.shrink.0);
        } else {
            x += i64::from(nd.width().0);
        }
        let (s, h) = ex[i];
        fst += s;
        fsh += h;
    }
    let excess = i64::from(width.0) - x;
    let clamp = |v: i64| v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    let ratio = if excess > 0 && st[1..].iter().all(|&v| v == 0) && fst > 0 {
        m::divide_scaled(clamp(excess), clamp(fst), 3)
    } else if excess < 0 && sh[1..].iter().all(|&v| v == 0) && fsh > 0 {
        m::divide_scaled(clamp(excess), clamp(fsh), 3)
    } else {
        0
    };
    let ratio = ratio.clamp(-1000, 1000);
    if ratio == 0 {
        return line;
    }
    // keep: subst_ex_font: every character in its expanded font, font kerns re-read
    subst_list(fonts, &mut line, ratio);
    line
}

/// `do_subst_font` over a list: every character (also in a discretionary's pre-,
/// post- and replacement text) in its font expanded by `ratio`.
fn subst_list(fonts: &mut FontStore, line: &mut [Node], ratio: i32) {
    use crate::microtype as m;
    for node in line.iter_mut() {
        match node {
            Node::Glyph(g) => {
                let k = m::subst_font(fonts, g.font, ratio);
                if k != g.font {
                    if let Some(c) = fonts.get(k).char(g.ch) {
                        g.width = c.width;
                    }
                    g.font = k;
                }
            }
            Node::Ligature(l) => {
                let k = m::subst_font(fonts, l.glyph.font, ratio);
                if k != l.glyph.font {
                    if let Some(c) = fonts.get(k).char(l.glyph.ch) {
                        l.glyph.width = c.width;
                    }
                    l.glyph.font = k;
                }
            }
            Node::Disc(d) => {
                subst_list(fonts, &mut d.pre, ratio);
                subst_list(fonts, &mut d.post, ratio);
                subst_list(fonts, &mut d.replace, ratio);
            }
            _ => {}
        }
    }
    // keep: font kerns keep their widths: pdfTeX's `hpack` substitutes the character before
    // a kern first, so `kern_stretch` sees two different fonts and leaves the kern
}

/// Builds vertical lists with TeX's interline glue (`append_to_vlist`, §679).
#[derive(Clone, Debug, Default)]
pub struct VListBuilder {
    list: NodeList,
    /// `\prevdepth`; `None` is TeX's `ignore_depth` (−1000pt).
    pub prev_depth: Option<Scaled>,
}

impl VListBuilder {
    /// An empty list with `\prevdepth` = ignore.
    pub fn new() -> VListBuilder {
        VListBuilder::default()
    }

    /// Appends a box with `\baselineskip`/`\lineskip` glue in front of it.
    pub fn append_box(
        &mut self,
        b: BoxNode,
        baseline_skip: Glue,
        line_skip: Glue,
        line_skip_limit: Scaled,
    ) {
        if let Some(pd) = self.prev_depth {
            let d = baseline_skip.width - pd - b.height;
            if d < line_skip_limit {
                self.list
                    .push(Node::glue_kind(line_skip, GlueKind::LineSkip));
            } else {
                let mut g = baseline_skip;
                g.width = d;
                self.list.push(Node::glue_kind(g, GlueKind::BaselineSkip));
            }
        }
        self.prev_depth = Some(b.depth);
        self.list.push(b.into_hlist());
    }

    /// Appends a node that is not a box (glue, penalty, kern, ...).
    /// Rules set `\prevdepth` to ignore, as in TeX.
    pub fn push(&mut self, node: Node) {
        if matches!(node, Node::Rule(_)) {
            self.prev_depth = None;
        }
        self.list.push(node);
    }

    /// Appends the lines of a paragraph with interline glue and penalties
    /// (the end of TeX's `post_line_break`).
    pub fn append_paragraph(&mut self, para: Paragraph, p: &ParParams) {
        for line in para.lines {
            self.append_box(line.hbox, p.baseline_skip, p.line_skip, p.line_skip_limit);
            self.list.extend(line.migrated);
            if line.penalty_after != 0 {
                self.list.push(Node::Penalty(line.penalty_after));
            }
        }
    }

    /// The last node, if any.
    pub fn last(&self) -> Option<&Node> {
        self.list.last()
    }

    /// The list so far.
    pub fn as_slice(&self) -> &[Node] {
        &self.list
    }

    /// Finishes the list.
    pub fn finish(self) -> NodeList {
        self.list
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC §6.2: Shape handles \hangindent like TeX §849.
    #[test]
    fn s6_2_hanging_indentation_shape() {
        let p = ParParams {
            hang_indent: Scaled::pt(20),
            hang_after: -2,
            ..ParParams::default()
        };
        let s = Shape::new(&p);
        assert_eq!(s.line(1), (Scaled::pt(325), Scaled::pt(20)));
        assert_eq!(s.line(2), (Scaled::pt(325), Scaled::pt(20)));
        assert_eq!(s.line(3), (Scaled::pt(345), Scaled::ZERO));
        let p = ParParams {
            par_shape: vec![
                (Scaled::pt(1), Scaled::pt(100)),
                (Scaled::pt(2), Scaled::pt(200)),
            ],
            ..ParParams::default()
        };
        let s = Shape::new(&p);
        assert_eq!(s.line(1), (Scaled::pt(100), Scaled::pt(1)));
        assert_eq!(s.line(5), (Scaled::pt(200), Scaled::pt(2)));
    }
}
