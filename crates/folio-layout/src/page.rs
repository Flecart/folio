//! The page builder (SPEC §6.3 step 1 and footnote inserts, step 3;
//! TeX: The Program §967–§1028).
//!
//! [`PageBuilder`] moves material from the contribution list to the current
//! page and breaks pages with TeX's page-cost formula (badness + penalty +
//! insert penalties), `\topskip` and `\maxdepth`. Insertions (footnotes) are
//! placed with TeX's rules, including splitting with `vert_break`. Float
//! placement (SPEC §6.3 step 2, `spec/floats.md`) is a P3 hook: a float
//! placer can read [`PageBuilder::page_goal`]/[`PageBuilder::page_total`] and
//! shrink the goal with [`PageBuilder::reserve`].

// keep: Variable names follow TeX: The Program (b, d, l, r, pi, ...) so the code
// can be checked against the WEB source section by section.
#![allow(
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::too_many_lines
)]

use crate::glue::Glue;
use crate::node::{BoxNode, GlueKind, Insert, Node, NodeList};
use crate::pack::{vpack, PackParams, PackSpec};
use crate::scaled::{badness, Scaled, AWFUL_BAD, EJECT_PENALTY, INF_BAD, INF_PENALTY};
use std::collections::{BTreeMap, VecDeque};

/// TeX's `deplorable`: cost of a page with badness ≥ 10000.
pub const DEPLORABLE: i32 = 100_000;

/// Parameters of an insertion class (`\skip n`, `\count n`, `\dimen n`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InsertClass {
    /// Space added to the page when the first insertion of the class appears.
    pub skip: Glue,
    /// Magnification of the insertion's height on the page, ×1000.
    pub count: i32,
    /// Maximum total size of the class on one page.
    pub max_size: Scaled,
}

impl InsertClass {
    /// LaTeX's `\footins` at 10pt: `\skip` 9pt plus 4pt minus 2pt,
    /// `\count` 1000, `\dimen` 8in.
    pub fn latex_footnotes() -> InsertClass {
        InsertClass {
            skip: Glue::new(Scaled::pt(9), Scaled::pt(4), Scaled::pt(2)),
            count: 1000,
            max_size: Scaled::parse("8in").unwrap_or(Scaled::MAX_DIMEN),
        }
    }
}

/// Page builder parameters.
#[derive(Clone, Debug, PartialEq)]
pub struct PageParams {
    /// `\vsize` (the text height).
    pub vsize: Scaled,
    /// `\maxdepth`.
    pub max_depth: Scaled,
    /// `\topskip`.
    pub top_skip: Glue,
    /// Insertion classes by number.
    pub inserts: BTreeMap<u8, InsertClass>,
}

impl PageParams {
    /// LaTeX `article` 10pt letterpaper: `\textheight` 550pt, `\maxdepth`
    /// 5pt, `\topskip` 10pt, footnotes in class 254 (`\footins`).
    pub fn latex_article_10pt() -> PageParams {
        let mut inserts = BTreeMap::new();
        inserts.insert(FOOTINS, InsertClass::latex_footnotes());
        PageParams {
            vsize: Scaled::pt(550),
            max_depth: Scaled::pt(5),
            top_skip: Glue::fixed(Scaled::pt(10)),
            inserts,
        }
    }
}

impl Default for PageParams {
    fn default() -> Self {
        PageParams::latex_article_10pt()
    }
}

/// The insertion class LaTeX allocates for footnotes (`\footins`); any
/// number works, this one is a convention.
pub const FOOTINS: u8 = 254;

/// A second footnote class set after the footnotes, as manyfoot's
/// `\DeclareNewFootnote` levels (acmart's authors' addresses and copyright notes,
/// SPEC §6.3 item 3). Each note is a level of its own: it brings its `\skip` and
/// rule in its material, and the class adds no skip.
pub const FOOTINS_B: u8 = 250;

/// The first, last and top marks of a page (TeX's `\firstmark`, `\botmark`,
/// `\topmark`; SPEC §6.3 item 4).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageMarks {
    /// `\topmark`: the last mark of the previous pages.
    pub top: Option<String>,
    /// `\firstmark`.
    pub first: Option<String>,
    /// `\botmark`.
    pub bot: Option<String>,
}

/// A page as produced by the page builder (TeX's `\box255` plus the
/// insertion boxes), before headers and footers are added.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    /// The main column, packed to `goal` (TeX's `best_size`).
    pub body: BoxNode,
    /// Insertion boxes by class (e.g. footnotes).
    pub inserts: BTreeMap<u8, BoxNode>,
    /// Marks by class.
    pub marks: BTreeMap<u16, PageMarks>,
    /// `\outputpenalty`: the penalty at the break (10000 if not a penalty).
    pub output_penalty: i32,
    /// The page cost of the chosen break.
    pub cost: i32,
    /// The goal height at the chosen break.
    pub goal: Scaled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Contents {
    Empty,
    InsertsOnly,
    BoxThere,
}

#[derive(Clone, Copy, Debug)]
struct PageIns {
    split_up: bool,
    height: Scaled,
    /// Index in the insert's list where it will be split (`None`: no break
    /// found, the whole remainder is held over).
    broken_ptr: Option<usize>,
    /// Page index of the insert node that is split.
    broken_ins: usize,
    last_ins: Option<usize>,
    best_ins: Option<usize>,
}

/// TeX's page builder, as an incremental state machine.
#[derive(Debug)]
pub struct PageBuilder {
    params: PageParams,
    contrib: VecDeque<Node>,
    page: NodeList,
    contents: Contents,
    goal: Scaled,
    max_depth: Scaled,
    total: Scaled,
    stretch: [Scaled; 4],
    shrink: Scaled,
    depth: Scaled,
    least_cost: i32,
    best_break: Option<usize>,
    best_size: Scaled,
    ins: BTreeMap<u8, PageIns>,
    insert_penalties: i32,
    marks: BTreeMap<u16, Option<String>>,
    pages: Vec<Page>,
    reserved: Scaled,
    /// The reservations applied to the current page's goal (restored by
    /// [`Self::restart`]).
    applied: Scaled,
    /// LaTeX's `\@addtobot`: `\global\maxdepth\z@` for the page being built.
    zero_depth: bool,
    /// Stop building after each fired page, so the caller can act as an output
    /// routine (set the next `\vsize`, reserve float space) before [`Self::resume`].
    pause: bool,
    /// The builder stopped after a page with contributions left.
    paused: bool,
}

impl PageBuilder {
    /// A builder with an empty page.
    pub fn new(params: PageParams) -> PageBuilder {
        PageBuilder {
            params,
            contrib: VecDeque::new(),
            page: Vec::new(),
            contents: Contents::Empty,
            goal: Scaled::ZERO,
            max_depth: Scaled::ZERO,
            total: Scaled::ZERO,
            stretch: [Scaled::ZERO; 4],
            shrink: Scaled::ZERO,
            depth: Scaled::ZERO,
            least_cost: AWFUL_BAD,
            best_break: None,
            best_size: Scaled::ZERO,
            ins: BTreeMap::new(),
            insert_penalties: 0,
            marks: BTreeMap::new(),
            pages: Vec::new(),
            reserved: Scaled::ZERO,
            applied: Scaled::ZERO,
            zero_depth: false,
            pause: false,
            paused: false,
        }
    }

    /// Makes the builder stop after every fired page (see [`Self::resume`]).
    pub fn pause_after_pages(&mut self) {
        self.pause = true;
    }

    /// The last node waiting on the contribution list: after [`Self::restart`], the
    /// end of the held page (or of its re-inserted insertions), which is what an
    /// output routine's `\lastskip` sees after `\unvbox\@holdpg`.
    pub fn last_contribution(&self) -> Option<&Node> {
        self.contrib.back()
    }

    /// `true` if contributions wait (the builder paused after a page).
    pub fn has_pending(&self) -> bool {
        self.paused
    }

    /// Continues building after a pause.
    pub fn resume(&mut self) {
        self.paused = false;
        self.build();
    }

    /// `\pagegoal` (`\vsize` until the page receives its first box).
    pub fn page_goal(&self) -> Scaled {
        if self.contents == Contents::Empty {
            self.params.vsize - self.reserved
        } else {
            self.goal
        }
    }

    /// `\pagetotal`.
    pub fn page_total(&self) -> Scaled {
        self.total
    }

    /// `\pagedepth`: the depth of the last box on the current page.
    pub fn page_depth(&self) -> Scaled {
        self.depth
    }

    /// The room the current page's insertions take: per class with material, its
    /// `\skip` plus the inserted height (what LaTeX's `\@specialoutput` adds to
    /// `\@pageht` as `\ht\footins + \skip\footins`).
    pub fn inserts_height(&self) -> Scaled {
        self.ins
            .iter()
            .filter(|(_, r)| r.height != Scaled::ZERO)
            .map(|(n, r)| {
                let skip = self
                    .params
                    .inserts
                    .get(n)
                    .map_or(Scaled::ZERO, |c| c.skip.width);
                skip + r.height
            })
            .fold(Scaled::ZERO, |a, b| a + b)
    }

    /// Float hook: reserves `h` of the current page's goal (e.g. for a top
    /// float). Takes effect immediately if the page has started, else when
    /// it starts.
    pub fn reserve(&mut self, h: Scaled) {
        if self.contents == Contents::Empty {
            self.reserved += h;
        } else {
            self.goal -= h;
            self.applied += h;
        }
    }

    /// LaTeX's float penalty when the page is not overfull (`\penalty-10004` fires
    /// `\output`, which holds the page in `\@holdpg` and puts it back, SPEC §6.3 item
    /// 2): the current page's material returns to the head of the contribution list
    /// and is rebuilt from an empty page, so every breakpoint on it is weighed again
    /// against the goal that holds after the float is placed (an earlier champion does
    /// not survive the float). The reservations on the page are kept. Nothing is
    /// built until the next [`Self::contribute`].
    pub fn restart(&mut self) {
        if self.contents == Contents::Empty {
            return;
        }
        let page = std::mem::take(&mut self.page);
        // keep: `\@reinserts`: the page's insertions of a class (its footnotes) come back as
        // one insertion after the held material (`\insert\footins{\unvbox\footins}`),
        // so they are weighed (and split) where the float was read
        let mut merged: BTreeMap<u8, Insert> = BTreeMap::new();
        let mut kept: NodeList = Vec::with_capacity(page.len());
        for n in page {
            match n {
                Node::Insert(i) if self.params.inserts.contains_key(&i.class) => {
                    match merged.get_mut(&i.class) {
                        Some(m) => {
                            m.height += i.height;
                            m.list.extend(i.list);
                        }
                        None => {
                            merged.insert(i.class, *i);
                        }
                    }
                }
                other => kept.push(other),
            }
        }
        kept.extend(merged.into_values().map(|i| Node::Insert(Box::new(i))));
        for n in kept.into_iter().rev() {
            self.contrib.push_front(n);
        }
        self.reserved += self.applied;
        self.applied = Scaled::ZERO;
        self.contents = Contents::Empty;
        self.depth = Scaled::ZERO;
        self.total = Scaled::ZERO;
        self.stretch = [Scaled::ZERO; 4];
        self.shrink = Scaled::ZERO;
        self.least_cost = AWFUL_BAD;
        self.best_break = None;
        self.ins.clear();
        self.insert_penalties = 0;
    }

    /// The breakpoint of LaTeX's float penalty (`\penalty-10004`, SPEC §6.3 item 2)
    /// without the output-routine round trip: when the page is already overfull
    /// there and an earlier break is feasible, TeX fires the page at that break
    /// (§1005), so the float is placed on the next page; otherwise the page goes on.
    pub fn float_point(&mut self) {
        if self.contents == Contents::BoxThere
            && self.page_badness() == AWFUL_BAD
            && self.least_cost < AWFUL_BAD
            && self.best_break.is_some()
        {
            self.fire_up();
            if self.pause {
                // keep: the caller acts as \output first (the next column's \vsize, its
                // floats), then resumes: the material after the break must not be
                // frozen into a page with the old goal
                self.paused = true;
            } else {
                self.build();
            }
        }
    }

    /// `\global\vsize` for the next page: the goal of a page that has not started
    /// yet (two-column output sets it to `\@colht` for every column, SPEC §6.3).
    pub fn set_vsize(&mut self, v: Scaled) {
        self.params.vsize = v;
    }

    /// Float hook: a bottom float was placed on the current page, so the page may not
    /// have depth (LaTeX's `\@addtobot` sets `\maxdepth` to 0 until the page is
    /// output, SPEC §6.3).
    pub fn bottom_float(&mut self) {
        self.zero_depth = true;
        if self.contents != Contents::Empty {
            self.max_depth = Scaled::ZERO;
        }
    }

    /// Puts material at the head of the contribution list without building, as an
    /// output routine's material is (TeX §1026); it is built at the next
    /// [`Self::contribute`] or [`Self::resume`].
    pub fn contribute_front(&mut self, nodes: impl IntoIterator<Item = Node>) {
        let nodes: Vec<Node> = nodes.into_iter().collect();
        for n in nodes.into_iter().rev() {
            self.contrib.push_front(n);
        }
    }

    /// Appends material to the contribution list and builds pages.
    pub fn contribute(&mut self, nodes: impl IntoIterator<Item = Node>) {
        self.contrib.extend(nodes);
        self.build();
    }

    /// Ends the document like LaTeX's `\clearpage`: `\vfil\penalty-10000`
    /// (if anything is pending) and returns the pages not taken yet.
    pub fn finish(mut self) -> Vec<Page> {
        if !self.page.is_empty() || !self.contrib.is_empty() {
            self.contrib.push_back(Node::glue(Glue::fil()));
            self.contrib.push_back(Node::Penalty(EJECT_PENALTY));
            self.build();
            while self.paused {
                self.resume();
            }
        }
        self.pages
    }

    /// Pages finished and not yet taken ([`PageBuilder::take_pages`]).
    pub fn pages(&self) -> &[Page] {
        &self.pages
    }

    /// Moves the finished pages out, so that a caller acting as `\output` ships them
    /// without copying; [`PageBuilder::finish`] then returns only the later ones.
    pub fn take_pages(&mut self) -> Vec<Page> {
        std::mem::take(&mut self.pages)
    }

    fn freeze(&mut self, c: Contents) {
        self.contents = c;
        self.goal = self.params.vsize - self.reserved;
        self.applied = self.reserved;
        self.reserved = Scaled::ZERO;
        self.max_depth = if self.zero_depth {
            Scaled::ZERO
        } else {
            self.params.max_depth
        };
        self.depth = Scaled::ZERO;
        self.total = Scaled::ZERO;
        self.stretch = [Scaled::ZERO; 4];
        self.shrink = Scaled::ZERO;
        self.least_cost = AWFUL_BAD;
    }

    fn page_badness(&self) -> i32 {
        if self.total < self.goal {
            if self.stretch[1] != Scaled::ZERO
                || self.stretch[2] != Scaled::ZERO
                || self.stretch[3] != Scaled::ZERO
            {
                0
            } else {
                badness(self.goal - self.total, self.stretch[0])
            }
        } else if self.total - self.goal > self.shrink {
            AWFUL_BAD
        } else {
            badness(self.total - self.goal, self.shrink)
        }
    }

    fn add_glue(&mut self, g: &mut Glue) {
        self.stretch[g.stretch_order.index()] += g.stretch;
        self.shrink += g.shrink;
        g.make_shrink_finite();
    }

    /// TeX's `build_page` (§994).
    #[allow(clippy::too_many_lines)]
    fn build(&mut self) {
        while let Some(mut p) = self.contrib.pop_front() {
            let pi: i32;
            match &mut p {
                Node::HList(_) | Node::VList(_) | Node::Rule(_) | Node::Image(_) => {
                    let (h, d) = box_hd(&p);
                    if self.contents != Contents::BoxThere {
                        // keep: §1001: initialize the page, insert \topskip glue
                        if self.contents == Contents::Empty {
                            self.freeze(Contents::BoxThere);
                        } else {
                            self.contents = Contents::BoxThere;
                        }
                        let mut g = self.params.top_skip;
                        g.width = if g.width > h {
                            g.width - h
                        } else {
                            Scaled::ZERO
                        };
                        self.contrib.push_front(p);
                        self.contrib
                            .push_front(Node::glue_kind(g, GlueKind::TopSkip));
                        continue;
                    }
                    self.total += self.depth + h;
                    self.depth = d;
                    self.contribute_node(p);
                    continue;
                }
                Node::Whatsit(_) | Node::Mark(_) => {
                    self.contribute_node(p);
                    continue;
                }
                Node::Glue(_) => {
                    if self.contents != Contents::BoxThere {
                        continue; // keep: discarded
                    }
                    if self.page.last().is_some_and(Node::is_non_discardable) {
                        pi = 0;
                    } else {
                        self.update_heights(&mut p);
                        self.contribute_node(p);
                        continue;
                    }
                }
                Node::Kern(_) => {
                    if self.contents != Contents::BoxThere {
                        continue;
                    }
                    match self.contrib.front() {
                        None => {
                            // keep: wait until the successor is known
                            self.contrib.push_front(p);
                            return;
                        }
                        Some(Node::Glue(_)) => pi = 0,
                        Some(_) => {
                            self.update_heights(&mut p);
                            self.contribute_node(p);
                            continue;
                        }
                    }
                }
                Node::Penalty(pen) => {
                    if self.contents != Contents::BoxThere {
                        continue;
                    }
                    pi = *pen;
                }
                Node::Insert(_) => {
                    self.append_insert(&p);
                    self.contribute_node(p);
                    continue;
                }
                _ => continue,
            }
            // keep: §1005: check if node p is a new champion breakpoint
            if pi < INF_PENALTY {
                let b = self.page_badness();
                let mut c = if b < AWFUL_BAD {
                    if pi <= EJECT_PENALTY {
                        pi
                    } else if b < INF_BAD {
                        b.saturating_add(pi).saturating_add(self.insert_penalties)
                    } else {
                        DEPLORABLE
                    }
                } else {
                    b
                };
                if self.insert_penalties >= 10_000 {
                    c = AWFUL_BAD;
                }
                if crate::debug_var("FOLIO_DBG_PAGETRACE") {
                    // keep: like `\tracingpages=1`
                    eprintln!(
                        "% t={} plus {} minus {} g={} b={b} p={pi} c={c}",
                        self.total, self.stretch[0], self.shrink, self.goal
                    );
                }
                if c <= self.least_cost {
                    self.best_break = Some(self.page.len());
                    self.best_size = self.goal;
                    self.least_cost = c;
                    for r in self.ins.values_mut() {
                        r.best_ins = r.last_ins;
                    }
                }
                if c == AWFUL_BAD || pi <= EJECT_PENALTY {
                    // keep: p is not yet on the page
                    self.contrib.push_front(p);
                    self.fire_up();
                    if self.pause {
                        self.paused = true;
                        return;
                    }
                    continue;
                }
            }
            if matches!(p, Node::Glue(_) | Node::Kern(_)) {
                self.update_heights(&mut p);
            }
            self.contribute_node(p);
        }
    }

    fn update_heights(&mut self, p: &mut Node) {
        let w = match p {
            Node::Kern(k) => k.width,
            Node::Glue(g) => {
                let mut spec = g.spec;
                self.add_glue(&mut spec);
                g.spec = spec;
                spec.width
            }
            _ => Scaled::ZERO,
        };
        self.total += self.depth + w;
        self.depth = Scaled::ZERO;
    }

    fn contribute_node(&mut self, p: Node) {
        // keep: §1003: make sure that page_max_depth is not exceeded
        if self.depth > self.max_depth {
            self.total += self.depth - self.max_depth;
            self.depth = self.max_depth;
        }
        self.page.push(p);
    }

    /// §1008: append an insertion to the current page.
    #[allow(clippy::map_entry)] // keep: the insert path also updates self.goal
    fn append_insert(&mut self, p: &Node) {
        let Node::Insert(ins) = p else { return };
        if self.contents == Contents::Empty {
            self.freeze(Contents::InsertsOnly);
        }
        let n = ins.class;
        let class = self.params.inserts.get(&n).copied().unwrap_or(InsertClass {
            skip: Glue::ZERO,
            count: 1000,
            max_size: Scaled::MAX_DIMEN,
        });
        let scale = |h: Scaled| {
            if class.count == 1000 {
                h
            } else {
                h.div_int(1000).mul_int(class.count)
            }
        };
        if !self.ins.contains_key(&n) {
            // keep: §1009: the insertion box starts empty on every page
            let mut q = class.skip;
            self.goal -= q.width;
            self.add_glue(&mut q);
            self.ins.insert(
                n,
                PageIns {
                    split_up: false,
                    height: Scaled::ZERO,
                    broken_ptr: None,
                    broken_ins: 0,
                    last_ins: None,
                    best_ins: None,
                },
            );
        }
        let here = self.page.len();
        let (goal, total, depth, shrink) = (self.goal, self.total, self.depth, self.shrink);
        let Some(r) = self.ins.get_mut(&n) else {
            return;
        };
        if r.split_up {
            self.insert_penalties = self.insert_penalties.saturating_add(ins.float_cost);
            return;
        }
        r.last_ins = Some(here);
        let delta = goal - total - depth + shrink;
        let h = scale(ins.height);
        if crate::debug_var("FOLIO_DBG_INS") {
            eprintln!("DBGI ins h={h} goal={goal} total={total} depth={depth} shrink={shrink} delta={delta}");
        }
        if (h <= Scaled::ZERO || h <= delta) && ins.height + r.height <= class.max_size {
            self.goal -= h;
            r.height += ins.height;
            return;
        }
        // keep: §1010: find the best way to split the insertion
        let mut w = if class.count <= 0 {
            Scaled::MAX_DIMEN
        } else {
            let w = goal - total - depth;
            if class.count == 1000 {
                w
            } else {
                w.div_int(class.count).mul_int(1000)
            }
        };
        if w > class.max_size - r.height {
            w = class.max_size - r.height;
        }
        let (q, best_hd) = vert_break(&ins.list, w, ins.depth);
        if crate::debug_var("FOLIO_DBG_INS") {
            eprintln!(
                "DBGI split to w={w} best={best_hd} at={q:?} of {}",
                ins.list.len()
            );
        }
        r.height += best_hd;
        let best_hd = scale(best_hd);
        self.goal -= best_hd;
        r.split_up = true;
        r.broken_ptr = q;
        r.broken_ins = here;
        match q {
            None => self.insert_penalties = self.insert_penalties.saturating_add(EJECT_PENALTY),
            Some(i) => {
                if let Some(Node::Penalty(pen)) = ins.list.get(i) {
                    self.insert_penalties = self.insert_penalties.saturating_add(*pen);
                }
            }
        }
    }

    /// TeX's `fire_up` with LaTeX-like default output (§1012–§1023).
    fn fire_up(&mut self) {
        let best = self
            .best_break
            .unwrap_or(self.page.len())
            .min(self.page.len());
        let mut page = std::mem::take(&mut self.page);
        let rest: Vec<Node> = page.split_off(best);
        let mut rest = rest;
        // keep: §1013: the break node, if a penalty, becomes \penalty10000 (it may
        // still be on the contribution list when it was the forcing node)
        let break_node = if rest.is_empty() {
            self.contrib.front_mut()
        } else {
            rest.first_mut()
        };
        let output_penalty = match break_node {
            Some(Node::Penalty(pen)) => {
                let v = *pen;
                *pen = INF_PENALTY;
                v
            }
            _ => INF_PENALTY,
        };
        let mut marks: BTreeMap<u16, PageMarks> = BTreeMap::new();
        for (class, m) in &self.marks {
            marks.insert(
                *class,
                PageMarks {
                    top: m.clone(),
                    first: None,
                    bot: m.clone(),
                },
            );
        }
        // keep: §1014–§1022: insertions and marks
        let mut boxes: BTreeMap<u8, NodeList> = BTreeMap::new();
        let mut held: NodeList = Vec::new();
        let mut body: NodeList = Vec::with_capacity(page.len());
        for (idx, node) in page.into_iter().enumerate() {
            match node {
                Node::Insert(mut ins) => {
                    let Some(r) = self.ins.get_mut(&ins.class) else {
                        held.push(Node::Insert(ins));
                        continue;
                    };
                    let Some(best_ins) = r.best_ins else {
                        held.push(Node::Insert(ins));
                        continue;
                    };
                    let target = boxes.entry(ins.class).or_default();
                    let mut wait = false;
                    if best_ins == idx {
                        if r.split_up && r.broken_ins == idx {
                            if let Some(bp) = r.broken_ptr {
                                let rest_list = ins.list.split_off(bp.min(ins.list.len()));
                                target.append(&mut ins.list);
                                let pruned = prune_page_top(rest_list, ins.split_top_skip);
                                if !pruned.is_empty() {
                                    let packed = vpack(
                                        pruned.clone(),
                                        PackSpec::Natural,
                                        Scaled::MAX_DIMEN,
                                        &quiet(),
                                    );
                                    ins.height = packed.node.height + packed.node.depth;
                                    ins.list = pruned;
                                    wait = true;
                                }
                            } else {
                                target.append(&mut ins.list);
                            }
                        } else {
                            target.append(&mut ins.list);
                        }
                        r.best_ins = None;
                    } else {
                        target.append(&mut ins.list);
                    }
                    if wait {
                        held.push(Node::Insert(ins));
                    }
                }
                Node::Mark(m) => {
                    let e = marks.entry(m.class).or_default();
                    if e.first.is_none() {
                        e.first = Some(m.text.clone());
                    }
                    e.bot = Some(m.text.clone());
                    body.push(Node::Mark(m));
                }
                other => body.push(other),
            }
        }
        for (class, m) in &mut marks {
            if m.first.is_none() {
                m.first.clone_from(&m.top);
            }
            self.marks.insert(*class, m.bot.clone());
        }
        let packed = vpack(
            body,
            PackSpec::Exactly(self.best_size),
            self.max_depth,
            &quiet(),
        );
        let inserts = boxes
            .into_iter()
            .map(|(k, list)| {
                (
                    k,
                    vpack(list, PackSpec::Natural, Scaled::MAX_DIMEN, &quiet()).node,
                )
            })
            .collect();
        self.pages.push(Page {
            body: packed.node,
            inserts,
            marks,
            output_penalty,
            cost: self.least_cost,
            goal: self.best_size,
        });
        // keep: §1017/§1023: start a new page; held-over insertions and the rest
        // of the page go back to the front of the contributions.
        self.contents = Contents::Empty;
        self.applied = Scaled::ZERO;
        self.depth = Scaled::ZERO;
        self.max_depth = Scaled::ZERO;
        self.zero_depth = false;
        self.total = Scaled::ZERO;
        self.best_break = None;
        self.ins.clear();
        self.insert_penalties = 0;
        for n in rest.into_iter().rev() {
            self.contrib.push_front(n);
        }
        for n in held.into_iter().rev() {
            self.contrib.push_front(n);
        }
    }
}

fn quiet() -> PackParams {
    PackParams {
        badness: INF_BAD,
        fuzz: Scaled::MAX_DIMEN,
        overfull_rule: Scaled::ZERO,
    }
}

/// The height and depth of a box, rule or image in a vertical list (zero otherwise).
pub fn box_hd(n: &Node) -> (Scaled, Scaled) {
    match n {
        Node::HList(b) | Node::VList(b) => (b.height, b.depth),
        Node::Rule(r) => (r.height.unwrap_or_default(), r.depth.unwrap_or_default()),
        Node::Image(i) => (i.height, i.depth),
        _ => (Scaled::ZERO, Scaled::ZERO),
    }
}

/// TeX's `vert_break(p, h, d)` (§970): the best place to break a vertical
/// list to height `h` with maximum depth `d`. Returns the index of the
/// break node (`None` for the end of the list) and the height plus depth of
/// the material before it.
pub fn vert_break(list: &[Node], h: Scaled, d: Scaled) -> (Option<usize>, Scaled) {
    let mut least_cost = AWFUL_BAD;
    let mut cur_height = Scaled::ZERO;
    let mut stretch = [Scaled::ZERO; 4];
    let mut shrink = Scaled::ZERO;
    let mut prev_dp = Scaled::ZERO;
    let mut best_place = None;
    let mut best_hd = Scaled::ZERO;
    let mut i = 0usize;
    loop {
        let node = list.get(i);
        // keep: §973
        let pi: Option<i32> = match node {
            None => Some(EJECT_PENALTY),
            Some(n @ (Node::HList(_) | Node::VList(_) | Node::Rule(_) | Node::Image(_))) => {
                let (bh, bd) = box_hd(n);
                cur_height += prev_dp + bh;
                prev_dp = bd;
                None
            }
            Some(Node::Glue(_)) => {
                if i > 0 && list[i - 1].is_non_discardable() {
                    Some(0)
                } else {
                    None
                }
            }
            Some(Node::Kern(_)) => match list.get(i + 1) {
                Some(Node::Glue(_)) => Some(0),
                _ => None,
            },
            Some(Node::Penalty(p)) => Some(*p),
            Some(_) => None,
        };
        if let Some(pi) = pi {
            if pi < INF_PENALTY {
                // keep: §974–§975
                let b = if cur_height < h {
                    if stretch[1] != Scaled::ZERO
                        || stretch[2] != Scaled::ZERO
                        || stretch[3] != Scaled::ZERO
                    {
                        0
                    } else {
                        badness(h - cur_height, stretch[0])
                    }
                } else if cur_height - h > shrink {
                    AWFUL_BAD
                } else {
                    badness(cur_height - h, shrink)
                };
                let b = if b < AWFUL_BAD {
                    if pi <= EJECT_PENALTY {
                        pi
                    } else if b < INF_BAD {
                        b + pi
                    } else {
                        DEPLORABLE
                    }
                } else {
                    b
                };
                if b <= least_cost {
                    best_place = if node.is_some() { Some(i) } else { None };
                    least_cost = b;
                    best_hd = cur_height + prev_dp;
                }
                if b == AWFUL_BAD || pi <= EJECT_PENALTY {
                    return (best_place, best_hd);
                }
            }
        }
        // keep: §976: update heights for glue and kern
        match node {
            Some(Node::Glue(g)) => {
                stretch[g.spec.stretch_order.index()] += g.spec.stretch;
                shrink += g.spec.shrink;
                cur_height += prev_dp + g.spec.width;
                prev_dp = Scaled::ZERO;
            }
            Some(Node::Kern(k)) => {
                cur_height += prev_dp + k.width;
                prev_dp = Scaled::ZERO;
            }
            _ => {}
        }
        if prev_dp > d {
            cur_height += prev_dp - d;
            prev_dp = d;
        }
        i += 1;
    }
}

/// TeX's `prune_page_top` (§968): removes discardable items from the top of
/// a split-off list and inserts `\splittopskip` glue before the first box.
pub fn prune_page_top(list: NodeList, split_top_skip: Glue) -> NodeList {
    let mut out = Vec::with_capacity(list.len() + 1);
    let mut iter = list.into_iter();
    for n in iter.by_ref() {
        match n {
            Node::HList(_) | Node::VList(_) | Node::Rule(_) | Node::Image(_) => {
                let (h, _) = box_hd(&n);
                let mut g = split_top_skip;
                g.width = if g.width > h {
                    g.width - h
                } else {
                    Scaled::ZERO
                };
                out.push(Node::glue_kind(g, GlueKind::SplitTopSkip));
                out.push(n);
                break;
            }
            Node::Whatsit(_) | Node::Mark(_) | Node::Insert(_) => out.push(n),
            _ => {} // keep: glue, kern, penalty: discarded
        }
    }
    out.extend(iter);
    out
}

/// Runs the page builder over a complete vertical list (SPEC §6.3).
pub fn build_pages(list: NodeList, params: &PageParams) -> Vec<Page> {
    let mut b = PageBuilder::new(params.clone());
    b.contribute(list);
    b.finish()
}

/// An insertion node for a footnote-like vertical list.
pub fn make_insert(
    class: u8,
    list: NodeList,
    split_top_skip: Glue,
    split_max_depth: Scaled,
    float_cost: i32,
) -> Node {
    let packed = vpack(list.clone(), PackSpec::Natural, Scaled::MAX_DIMEN, &quiet());
    Node::Insert(Box::new(Insert {
        class,
        list,
        height: packed.node.height + packed.node.depth,
        depth: split_max_depth,
        split_top_skip,
        float_cost,
    }))
}
