//! Incremental re-layout (SPEC §7 "Incremental re-layout", ADR-0019).
//!
//! A §7 iteration differs from the previous one only through the page values it
//! reads ([`Engine::page_of`]), and those print text in a few places (`\pageref`, page
//! lists, the index). The engine is deterministic, so up to the first body node whose
//! reads changed it would repeat the previous iteration exactly, and once its state
//! after such a node is again the previous iteration's at the same node, it would
//! repeat the previous iteration up to the next changed read.
//!
//! An iteration therefore records *checkpoints* at boundaries between the nodes of
//! `Document::body`: a copy of the engine's state (fonts, the group stack, the
//! contexts and every other field that the following nodes read; the main vertical
//! list only from its last line on), its [`fingerprint`](Engine::fingerprint), and the
//! lengths of the append-only tables (diagnostics, markers, floats, links, reads). It
//! keeps the main vertical list and those tables as they end ([`History`]).
//!
//! The next iteration starts from the last checkpoint before the first node whose read
//! value changed, with the previous list and tables up to it. After setting a changed
//! node, at each boundary where the previous iteration has a checkpoint it compares
//! fingerprints; when they agree it takes the previous material up to the last
//! checkpoint before the next changed read and continues from that checkpoint's state
//! ("landing"). The pages are always built again from the whole list.
//!
//! The main list is only ever changed at its end: material goes after the last line,
//! and `\addvspace`, `\addpenalty`, `\unskip` and the leaders of a contents line reach
//! back at most to the last line (an hlist), which is never removed. So the list
//! before a checkpoint's last line is final, and a checkpoint keeps the rest (its
//! *tail*); two states agree only if their tails do.

use super::{Ctx, Deferred, Engine, FloatBox, PageMarker, PageRefs, State, VItem};
use folio_diag::Diagnostic;
use folio_layout::{FontId, Node as LNode, Scaled};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// Checkpoints a first iteration takes at regular intervals, besides those right after
/// a page read.
const REGULAR: usize = 64;

/// Checkpoints taken at the paragraph boundaries after a node that read a page value:
/// where a changed paragraph has ended and the state can agree again.
const AFTER_READ: u8 = 3;

/// The engine fields that the nodes after a boundary read, as a checkpoint copies them
/// (the main context without its vertical list). The font lookup caches are not copied:
/// they map to fonts of the store, which a restored store has with the same ids, so a
/// lookup they miss finds the same font again.
#[derive(Clone)]
struct Snapshot {
    fonts: folio_layout::FontStore,
    mt_done: BTreeSet<FontId>,
    langs: BTreeMap<String, u8>,
    images: folio_pdf::ImageStore,
    image_cache: Arc<super::ImageCache>,
    footnotes: u32,
    warned: BTreeSet<String>,
    stack: Vec<State>,
    ctx: Vec<Ctx>,
    geom: crate::class::Geometry,
    base_geom: crate::class::Geometry,
    enc: crate::encoding::Encoding,
    par_override: Option<super::blocks::ParOverride>,
    icr_pending: bool,
    sync_pending: Option<u32>,
    cur_left_mark: String,
    pending_vspace: Vec<folio_layout::Glue>,
    leader_box: Option<(FontId, Scaled, Scaled, folio_layout::MarkerId)>,
    pending_parfill: Option<folio_layout::Glue>,
    pending_floats: Vec<usize>,
    wrap: Option<super::boxes::WrapState>,
    resume_after_display: bool,
    float_top: bool,
    before_display: bool,
    resume_club: bool,
    lst_cell: Option<Scaled>,
    clear_single: bool,
    cols: u8,
    in_multicol: u8,
    vrcnt: u32,
    multicol_topskip: Option<Scaled>,
    margin_notes: u32,
    beamer_slide: Option<(Option<usize>, Option<usize>, u32)>,
    beamer_cont: Option<u32>,
}

/// The lengths of the append-only tables at a checkpoint.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Logs {
    diags: usize,
    links: usize,
    markers: usize,
    deferred: usize,
    overlays: usize,
    floats: usize,
    reads: usize,
}

/// The engine at the boundary before body node `top`.
#[derive(Clone)]
struct Checkpoint {
    top: usize,
    fp: u128,
    snap: Arc<Snapshot>,
    /// The main list's tail: from its last hlist (or its start) on.
    tail_at: usize,
    tail: Arc<Vec<VItem>>,
    logs: Logs,
}

/// What an iteration leaves for the next one (SPEC §7 "Incremental re-layout").
pub struct History {
    /// The page values this iteration read.
    refs: PageRefs,
    cps: Vec<Checkpoint>,
    /// Every page value read, with the body node that read it.
    reads: Vec<(usize, String)>,
    /// The main vertical list and the tables as the body ended.
    items: Vec<VItem>,
    diags: Vec<Diagnostic>,
    links: Vec<(String, String)>,
    markers: Vec<PageMarker>,
    deferred: Vec<Deferred>,
    overlays: Vec<(crate::packages::tikz::Picture, State)>,
    floats: Vec<FloatBox>,
}

impl std::fmt::Debug for History {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("History")
            .field("checkpoints", &self.cps.len())
            .field("reads", &self.reads.len())
            .finish_non_exhaustive()
    }
}

/// One iteration's use of the previous history and its own recording.
pub(crate) struct Plan {
    prev: Option<Box<History>>,
    n: usize,
    /// Record checkpoints (the document reads page values).
    record: bool,
    /// The nodes whose reads changed since the previous iteration, in order.
    changed: Vec<usize>,
    /// The nodes that read in the previous iteration: checkpoints go before them.
    read_tops: Vec<usize>,
    every: usize,
    next_regular: usize,
    after_read: u8,
    /// A changed node was set since the last restart or landing: try to land.
    armed: bool,
    cps: Vec<Checkpoint>,
    /// The fingerprint at the current boundary, if computed.
    fp_at: Option<(usize, u128)>,
    /// `FOLIO_DBG_RELAYOUT`: nodes set, landings, failed comparisons.
    stats: Option<(usize, usize, usize)>,
    /// The parts of the main list this iteration set itself, as (from, to) in its list
    /// and in the previous one's ([`Plan::converges`]), and the start of the open one.
    segs: Vec<(usize, usize, usize, usize)>,
    seg_from: Option<(usize, usize)>,
}

impl Plan {
    pub(crate) fn new(e: &Engine<'_>, prev: Option<Box<History>>, n: usize) -> Plan {
        let off = folio_layout::debug_var("FOLIO_DBG_NO_RELAYOUT");
        let prev = prev.filter(|_| !off);
        let record = !off && (e.doc.settings.page_reads || prev.is_some());
        let (mut changed, mut read_tops) = (Vec::new(), Vec::new());
        if let Some(h) = &prev {
            for (top, key) in &h.reads {
                read_tops.push(*top);
                if h.refs.get(key) != e.refs.get(key) {
                    changed.push(*top);
                }
            }
            changed.dedup();
            read_tops.dedup();
        }
        let every = (n / REGULAR).max(16);
        Plan {
            prev,
            n,
            record,
            changed,
            read_tops,
            every,
            next_regular: 0,
            after_read: 0,
            armed: false,
            cps: Vec::new(),
            fp_at: None,
            stats: folio_layout::debug_var("FOLIO_DBG_RELAYOUT").then_some((0, 0, 0)),
            segs: Vec::new(),
            seg_from: Some((0, 0)),
        }
    }

    /// Restores the last checkpoint of the previous iteration before its first changed
    /// read; returns the node to go on from (0: from the start).
    pub(crate) fn restart(&mut self, e: &mut Engine<'_>) -> usize {
        let Some(h) = self.prev.as_deref_mut() else {
            return 0;
        };
        let first = self.changed.first().copied().unwrap_or(self.n);
        let Some(k) = h.cps.iter().rposition(|c| c.top <= first) else {
            return 0;
        };
        let cp = &h.cps[k];
        e.restore(&cp.snap);
        let main = &mut e.ctx[0].v.items;
        main.clear();
        main.extend(take(&mut h.items[..cp.tail_at]));
        main.extend(cp.tail.iter().cloned());
        self.seg_from = Some((cp.tail_at, cp.tail_at));
        let l = cp.logs;
        e.diags = h.diags[..l.diags].to_vec();
        *e.link_dests.borrow_mut() = h.links[..l.links].to_vec();
        e.markers = h.markers[..l.markers].to_vec();
        e.deferred = h.deferred[..l.deferred].to_vec();
        e.tikz_overlays = h.overlays[..l.overlays].to_vec();
        e.floats = h.floats[..l.floats].to_vec();
        let reads = &h.reads[..l.reads];
        e.ref_reads
            .borrow_mut()
            .extend(reads.iter().map(|(_, k)| k.clone()));
        *e.read_log.borrow_mut() = reads.to_vec();
        e.reload_languages();
        if self.record {
            self.cps = h.cps[..=k].to_vec();
        }
        self.next_regular = cp.top + self.every;
        cp.top
    }

    /// At the boundary before node `i`, after a changed node: when the state agrees
    /// with the previous iteration's checkpoint there, takes the previous material up to
    /// its last checkpoint before the next changed node and returns that node.
    pub(crate) fn land(&mut self, e: &mut Engine<'_>, i: usize) -> Option<usize> {
        if !self.armed {
            return None;
        }
        let h = self.prev.as_deref_mut()?;
        let p = h.cps.binary_search_by_key(&i, |c| c.top).ok()?;
        let next = match self.changed.binary_search(&i) {
            Ok(_) => return None,
            Err(k) => self.changed.get(k).copied().unwrap_or(self.n),
        };
        let l = h.cps.iter().rposition(|c| c.top <= next)?;
        if l <= p {
            return None;
        }
        let fp = e.fingerprint();
        self.fp_at = Some((i, fp));
        let (pc, lc) = (&h.cps[p], &h.cps[l]);
        let items = &mut h.items;
        if fp != pc.fp {
            if let Some(s) = &mut self.stats {
                s.2 += 1;
            }
            return None;
        }
        if let Some(s) = &mut self.stats {
            s.1 += 1;
        }
        // keep: the tails agree, so this list's tail starts `pc.tail.len()` from its end
        let main = &mut e.ctx[0].v.items;
        let t1 = main.len() - pc.tail.len();
        main.truncate(t1);
        main.extend(take(&mut items[pc.tail_at..lc.tail_at]));
        main.extend(lc.tail.iter().cloned());
        if let Some((a1, a0)) = self.seg_from.take() {
            self.segs.push((a1, t1, a0, pc.tail_at));
        }
        self.seg_from = Some((t1 + (lc.tail_at - pc.tail_at), lc.tail_at));
        let (from, to) = (pc.logs, lc.logs);
        let d_diags = e.diags.len() as isize - from.diags as isize;
        let d_reads = e.read_log.borrow().len() as isize - from.reads as isize;
        let d_items = t1 as isize - pc.tail_at as isize;
        e.diags.extend_from_slice(&h.diags[from.diags..to.diags]);
        e.link_dests
            .borrow_mut()
            .extend_from_slice(&h.links[from.links..to.links]);
        e.markers
            .extend_from_slice(&h.markers[from.markers..to.markers]);
        e.deferred
            .extend_from_slice(&h.deferred[from.deferred..to.deferred]);
        e.tikz_overlays
            .extend_from_slice(&h.overlays[from.overlays..to.overlays]);
        e.floats
            .extend_from_slice(&h.floats[from.floats..to.floats]);
        let reads = &h.reads[from.reads..to.reads];
        e.ref_reads
            .borrow_mut()
            .extend(reads.iter().map(|(_, k)| k.clone()));
        e.read_log.borrow_mut().extend_from_slice(reads);
        e.restore(&lc.snap);
        e.reload_languages();
        if self.record {
            let shift = |v: usize, d: isize| (v as isize + d) as usize;
            for c in &h.cps[p + 1..=l] {
                let mut c = c.clone();
                c.tail_at = shift(c.tail_at, d_items);
                c.logs.diags = shift(c.logs.diags, d_diags);
                c.logs.reads = shift(c.logs.reads, d_reads);
                self.cps.push(c);
            }
        }
        self.armed = false;
        self.next_regular = lc.top + self.every;
        Some(lc.top)
    }

    /// Takes a checkpoint before node `i` when one is due.
    pub(crate) fn checkpoint(&mut self, e: &mut Engine<'_>, i: usize) {
        if !self.record || self.cps.last().is_some_and(|c| c.top >= i) {
            return;
        }
        let quiet = e.ctx.len() == 1 && e.ctx[0].par.is_none();
        let due = i >= self.n
            || i >= self.next_regular
            || self.read_tops.binary_search(&i).is_ok()
            || (self.after_read > 0 && quiet);
        if !due {
            return;
        }
        if self.after_read > 0 && quiet {
            self.after_read -= 1;
        }
        if i >= self.next_regular {
            self.next_regular = i + self.every;
        }
        let fp = match self.fp_at {
            Some((at, fp)) if at == i => fp,
            _ => e.fingerprint(),
        };
        let main = &e.ctx[0].v.items;
        let tail_at = tail_start(main);
        let logs = e.logs();
        self.cps.push(Checkpoint {
            top: i,
            fp,
            snap: Arc::new(e.snapshot()),
            tail_at,
            tail: Arc::new(e.ctx[0].v.items[tail_at..].to_vec()),
            logs,
        });
    }

    /// After setting node `i`.
    pub(crate) fn after_node(&mut self, e: &Engine<'_>, i: usize) {
        if let Some(s) = &mut self.stats {
            s.0 += 1;
        }
        if self.changed.binary_search(&i).is_ok() {
            self.armed = true;
        }
        if e.read_log.borrow().last().is_some_and(|(t, _)| *t == i) {
            self.after_read = AFTER_READ;
        }
    }

    /// The history for the next iteration, if this one read a page value.
    pub(crate) fn finish(mut self, e: &Engine<'_>, items: &[VItem]) -> Option<Box<History>> {
        let reads = e.read_log.borrow();
        let keep = self.record && !reads.is_empty() && !self.converges(e, items);
        if let Some((set, landed, missed)) = self.stats {
            eprintln!(
                "relayout: {set} of {} nodes set, {landed} landing(s), {missed} miss(es), \
                 {} checkpoint(s), {} changed node(s), history {keep}",
                self.n,
                self.cps.len(),
                self.changed.len()
            );
        }
        // keep: the previous history is not needed any more: freed (on another thread) before
        // this one copies the list, so that no three lists are alive at once
        let prev = self.prev.take();
        let _ = std::thread::Builder::new().spawn(move || drop(prev));
        if !keep {
            return None;
        }
        Some(Box::new(History {
            refs: e.refs.clone(),
            cps: self.cps,
            reads: reads.clone(),
            items: items.to_vec(),
            diags: e.diags.clone(),
            links: e.link_dests.borrow().clone(),
            markers: e.markers.clone(),
            deferred: e.deferred.clone(),
            overlays: e.tikz_overlays.clone(),
            floats: e.floats.clone(),
        }))
    }
}

impl Plan {
    /// Whether this iteration's pages will give the page values it read, so that no
    /// further iteration needs its history: the parts it set itself are, item by item,
    /// as tall as the previous iteration's (with the same anchors, markers and inserts,
    /// [`vsig`]) up to a first difference, and no anchor whose page it read, no float
    /// holding one and no `LastPage` comes at or after that difference. The pages before
    /// it are then the previous iteration's, and those values with them. (A wrong `true`
    /// costs a full layout of the next iteration, not a different output.)
    fn converges(&self, e: &Engine<'_>, items: &[VItem]) -> bool {
        let Some(h) = self.prev.as_deref() else {
            return false;
        };
        let mut segs = self.segs.clone();
        if let Some((a1, a0)) = self.seg_from {
            segs.push((a1, items.len(), a0, h.items.len()));
        }
        let mut first = None;
        for (a1, b1, a0, b0) in segs {
            let (new, old) = (&items[a1..b1], &h.items[a0..b0]);
            let k = new
                .iter()
                .zip(old)
                .position(|(x, y)| vsig(x, &e.floats, &e.markers) != vsig(y, &h.floats, &h.markers))
                .or((new.len() != old.len()).then_some(new.len().min(old.len())));
            if let Some(k) = k {
                first = Some(a1 + k);
                break;
            }
        }
        let Some(x) = first else { return true };
        let reads = e.ref_reads.borrow();
        if reads.contains("@lastpage") {
            return false;
        }
        let mut anchors = Vec::new();
        for f in &e.floats {
            dests(&f.vbox.list, &mut anchors);
        }
        for it in &items[x..] {
            match it {
                VItem::N(n) => dests(std::slice::from_ref(n), &mut anchors),
                VItem::MultiCol(m) => dests(&m.list, &mut anchors),
                VItem::Tcb(_) => return false,
                _ => {}
            }
        }
        !anchors.iter().any(|a| reads.contains(*a))
    }
}

/// The names of the destinations in `list`.
fn dests<'a>(list: &'a [LNode], out: &mut Vec<&'a str>) {
    for n in list {
        match n {
            LNode::Whatsit(w) => {
                if let folio_layout::Whatsit::Dest { name } = &**w {
                    out.push(name);
                }
            }
            LNode::HList(b) | LNode::VList(b) => dests(&b.list, out),
            LNode::Insert(i) => dests(&i.list, out),
            LNode::Disc(d) => dests(&d.replace, out),
            _ => {}
        }
    }
}

/// What the page builder sees of a main-list item: a box's height, depth and shift and
/// the anchors, page markers and inserts inside it (not its characters); a float's
/// box and placement; any other node whole.
fn vsig(it: &VItem, floats: &[FloatBox], markers: &[PageMarker]) -> u64 {
    fn inner(list: &[LNode], markers: &[PageMarker], h: &mut impl Hasher) {
        for n in list {
            match n {
                LNode::Whatsit(w) => match &**w {
                    folio_layout::Whatsit::Dest { name } => name.hash(h),
                    folio_layout::Whatsit::Marker(id) => {
                        format!("{:?}", markers.get(id.0 as usize)).hash(h);
                    }
                    _ => {}
                },
                LNode::Insert(i) => i.hash(h),
                LNode::HList(b) | LNode::VList(b) => inner(&b.list, markers, h),
                LNode::Disc(d) => inner(&d.replace, markers, h),
                _ => {}
            }
        }
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    match it {
        VItem::N(LNode::HList(b) | LNode::VList(b)) => {
            (
                matches!(it, VItem::N(LNode::HList(_))),
                b.height,
                b.depth,
                b.shift,
            )
                .hash(&mut h);
            inner(&b.list, markers, &mut h);
        }
        VItem::N(n) => {
            n.hash(&mut h);
            inner(std::slice::from_ref(n), markers, &mut h);
        }
        VItem::Float(i) => {
            let f = floats.get(*i);
            f.map(|f| (f.kind, f.wide, f.h, f.t, f.b, f.p, f.bang, f.in_par))
                .hash(&mut h);
            f.map(|f| (f.vbox.height, f.vbox.depth)).hash(&mut h);
            if let Some(f) = f {
                inner(&f.vbox.list, markers, &mut h);
            }
        }
        _ => format!("{it:?}").hash(&mut h),
    }
    h.finish()
}

/// Moves the items out of `items` (each range of the previous list is taken once:
/// the restart's prefix, then the landings' ranges in order).
fn take(items: &mut [VItem]) -> impl Iterator<Item = VItem> + '_ {
    items
        .iter_mut()
        .map(|it| std::mem::replace(it, VItem::FloatBarrier))
}

/// Where a main list's tail starts: its last hlist (a line), else its start.
fn tail_start(items: &[VItem]) -> usize {
    items
        .iter()
        .rposition(|it| matches!(it, VItem::N(LNode::HList(_))))
        .unwrap_or(0)
}

/// A `fmt::Write` into two hashers (a 128-bit fingerprint).
struct Fp(
    std::collections::hash_map::DefaultHasher,
    std::collections::hash_map::DefaultHasher,
);

impl Hasher for Fp {
    fn write(&mut self, bytes: &[u8]) {
        self.0.write(bytes);
        self.1.write(bytes);
    }
    fn finish(&self) -> u64 {
        self.0.finish()
    }
}

impl std::fmt::Write for Fp {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.0.write(s.as_bytes());
        self.1.write(s.as_bytes());
        Ok(())
    }
}

impl Engine<'_> {
    /// The lengths of the append-only tables.
    fn logs(&self) -> Logs {
        Logs {
            diags: self.diags.len(),
            links: self.link_dests.borrow().len(),
            markers: self.markers.len(),
            deferred: self.deferred.len(),
            overlays: self.tikz_overlays.len(),
            floats: self.floats.len(),
            reads: self.read_log.borrow().len(),
        }
    }

    /// A hash of everything the following body nodes can read: the state a
    /// [`Snapshot`] copies (less the caches, which only remember results), the main
    /// list's tail and the lengths of the tables that the material refers to by index.
    /// Every field is named, so that a new one has to be placed here.
    fn fingerprint(&self) -> u128 {
        let Engine {
            doc: _,
            ast: _,
            resolver: _,
            opts: _,
            refs: _,
            ref_reads: _,
            top: _,
            read_log: _,
            link_dests,
            fonts,
            nfss: _,
            font_cache: _,
            text_fonts: _,
            mt_opts: _,
            mt_cfg: _,
            mt_done,
            raw_cache: _,
            hyph: _,
            langs,
            images,
            image_cache: _,
            footnotes,
            diags: _,
            warned,
            stack,
            ctx,
            floats,
            geom,
            base_geom,
            enc,
            math: _,
            par_override,
            icr_pending,
            sync_pending,
            cur_left_mark,
            pending_vspace,
            leader_box,
            markers,
            tikz_overlays,
            deferred,
            pending_parfill,
            pending_floats,
            wrap,
            resume_after_display,
            float_top,
            before_display,
            resume_club,
            lst_cell,
            clear_single,
            cols,
            in_multicol,
            vrcnt,
            multicol_topskip,
            margin_notes,
            beamer_slide,
            beamer_cont,
        } = self;
        let mut h = Fp(Default::default(), Default::default());
        h.1.write_u8(1);
        (
            link_dests.borrow().len(),
            markers.len(),
            tikz_overlays.len(),
            deferred.len(),
            floats.len(),
            images.len(),
            fonts.len(),
        )
            .hash(&mut h);
        for (_, f) in fonts.iter() {
            (&f.name, f.size, f.hyphen_char, f.skew_char, f.mt.is_some()).hash(&mut h);
        }
        (
            mt_done, langs, footnotes, warned, stack, geom, base_geom, enc,
        )
            .hash(&mut h);
        (
            par_override,
            icr_pending,
            sync_pending,
            cur_left_mark,
            pending_vspace,
            leader_box,
        )
            .hash(&mut h);
        (
            pending_parfill,
            pending_floats,
            wrap,
            resume_after_display,
            float_top,
        )
            .hash(&mut h);
        (
            before_display,
            resume_club,
            lst_cell,
            clear_single,
            cols,
            in_multicol,
        )
            .hash(&mut h);
        (
            vrcnt,
            multicol_topskip,
            margin_notes,
            beamer_slide,
            beamer_cont,
        )
            .hash(&mut h);
        for (k, c) in ctx.iter().enumerate() {
            let Ctx {
                kind,
                v,
                par,
                width,
                left,
                mp_footnotes,
                mp_top,
                nobreak,
                endpe,
                runin,
                label,
                list_depth,
                no_indent_next,
                club_next,
            } = c;
            let items = if k == 0 {
                &v.items[tail_start(&v.items)..]
            } else {
                &v.items[..]
            };
            items.len().hash(&mut h);
            for it in items {
                match it {
                    VItem::N(n) => n.hash(&mut h),
                    _ => {
                        let _ = write!(h, "{it:?}");
                    }
                }
            }
            (kind, v.prev_depth, par, width, left, mp_footnotes, mp_top).hash(&mut h);
            (
                nobreak,
                endpe,
                runin,
                label,
                list_depth,
                no_indent_next,
                club_next,
            )
                .hash(&mut h);
        }
        (u128::from(h.0.finish()) << 64) | u128::from(h.1.finish())
    }

    /// A copy of the state (the main context without its vertical list).
    fn snapshot(&mut self) -> Snapshot {
        let main = std::mem::take(&mut self.ctx[0].v.items);
        let s = Snapshot {
            fonts: self.fonts.clone(),
            mt_done: self.mt_done.clone(),
            langs: self.langs.clone(),
            images: self.images.clone(),
            image_cache: self.image_cache.clone(),
            footnotes: self.footnotes,
            warned: self.warned.clone(),
            stack: self.stack.clone(),
            ctx: self.ctx.clone(),
            geom: self.geom.clone(),
            base_geom: self.base_geom.clone(),
            enc: self.enc,
            par_override: self.par_override,
            icr_pending: self.icr_pending,
            sync_pending: self.sync_pending,
            cur_left_mark: self.cur_left_mark.clone(),
            pending_vspace: self.pending_vspace.clone(),
            leader_box: self.leader_box,
            pending_parfill: self.pending_parfill,
            pending_floats: self.pending_floats.clone(),
            wrap: self.wrap.clone(),
            resume_after_display: self.resume_after_display,
            float_top: self.float_top,
            before_display: self.before_display,
            resume_club: self.resume_club,
            lst_cell: self.lst_cell,
            clear_single: self.clear_single,
            cols: self.cols,
            in_multicol: self.in_multicol,
            vrcnt: self.vrcnt,
            multicol_topskip: self.multicol_topskip,
            margin_notes: self.margin_notes,
            beamer_slide: self.beamer_slide,
            beamer_cont: self.beamer_cont,
        };
        self.ctx[0].v.items = main;
        s
    }

    /// Sets the state from `s`; the main list keeps its items.
    fn restore(&mut self, s: &Snapshot) {
        let main = std::mem::take(&mut self.ctx[0].v.items);
        let s = s.clone();
        self.fonts = s.fonts;
        self.mt_done = s.mt_done;
        self.langs = s.langs;
        self.images = s.images;
        self.image_cache = s.image_cache;
        self.footnotes = s.footnotes;
        self.warned = s.warned;
        self.stack = s.stack;
        self.ctx = s.ctx;
        self.geom = s.geom;
        self.base_geom = s.base_geom;
        self.enc = s.enc;
        self.par_override = s.par_override;
        self.icr_pending = s.icr_pending;
        self.sync_pending = s.sync_pending;
        self.cur_left_mark = s.cur_left_mark;
        self.pending_vspace = s.pending_vspace;
        self.leader_box = s.leader_box;
        self.pending_parfill = s.pending_parfill;
        self.pending_floats = s.pending_floats;
        self.wrap = s.wrap;
        self.resume_after_display = s.resume_after_display;
        self.float_top = s.float_top;
        self.before_display = s.before_display;
        self.resume_club = s.resume_club;
        self.lst_cell = s.lst_cell;
        self.clear_single = s.clear_single;
        self.cols = s.cols;
        self.in_multicol = s.in_multicol;
        self.vrcnt = s.vrcnt;
        self.multicol_topskip = s.multicol_topskip;
        self.margin_notes = s.margin_notes;
        self.beamer_slide = s.beamer_slide;
        self.beamer_cont = s.beamer_cont;
        self.ctx[0].v.items = main;
    }

    /// Loads the patterns of the languages numbered in `langs` that the hyphenator
    /// lacks (a restored state can know languages this engine has not met).
    fn reload_languages(&mut self) {
        for (name, &n) in &self.langs {
            if self.hyph.language(n).is_none() {
                let file = crate::language::Language::from_babel(name).patterns();
                if let Ok(p) = folio_layout::Patterns::load(self.resolver, file) {
                    self.hyph.add_language(n, p);
                }
            }
        }
    }
}
