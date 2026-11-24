//! Layout of the document tree (SPEC §6): fonts, paragraphs, vertical material,
//! lists, tables, floats and pages.
//!
//! The [`Engine`] walks the [`Document`] once per §7 iteration. It keeps a stack of
//! group-scoped [`State`]s (font axes, paragraph alignment, lengths, language) and a
//! stack of contexts: the main vertical list, inner vertical boxes (minipage, float
//! bodies, footnote texts) and horizontal boxes (`\mbox`). Paragraphs collect
//! horizontal items and are broken with Knuth–Plass when they end; the main vertical
//! list then goes through the page builder with the float placement of
//! `spec/floats.md` ([`pages`]).

mod acmtitle;
#[path = "../packages/beamer/typeset.rs"]
mod beamer;
mod bib;
mod blocks;
#[path = "../packages/boxes/typeset.rs"]
mod boxes;
mod color;
mod inline;
mod links;
#[path = "../packages/listings/typeset.rs"]
mod listings;
pub mod pages;
#[path = "../packages/picture/typeset.rs"]
mod picture;
mod relayout;
mod table;
#[path = "../packages/tikz/typeset.rs"]
mod tikz;
mod titles;
#[path = "../packages/xy/typeset.rs"]
mod xy;

use crate::class::{self, Geometry};
use crate::dims::{self, LengthEnv};
use crate::encoding::Encoding;
use crate::language::Language;
use crate::nfss::Nfss;
use crate::tree::{Document, Family, FontDecl, Node, ParDecl, Series, Shape, Size};
use folio_diag::{codes, Diagnostic};
use folio_layout::{
    hpack, vpack, BoxNode, FileResolver, FontId, FontSize, FontStore, Glue, GlueKind, Hyphenator,
    LcCodes, Node as LNode, NodeList, PackParams, PackSpec, Patterns, Scaled, Whatsit,
};
use folio_syntax::Ast;
use std::collections::BTreeMap;
use std::sync::Arc;

pub use inline::HItem;
pub(crate) use links::{dest_names, link_borders, LINK_DEST};
pub use relayout::History;

/// Page-dependent values from the previous iteration (§7): anchor/label → page string.
pub type PageRefs = BTreeMap<String, String>;

/// Options of a layout run.
#[derive(Clone, Debug, Default)]
pub struct LayoutOptions {
    /// Where images are looked up (SPEC §5.8 "Document files"), each directory also
    /// with every `\graphicspath` entry.
    pub dirs: crate::SearchDirs,
}

/// The group-scoped typesetting state.
#[derive(Clone, Debug, Hash)]
pub struct State {
    pub(crate) family: Family,
    pub(crate) series: Series,
    pub(crate) shape: Shape,
    pub(crate) size: Size,
    /// Explicit size in sp (from `\fontsize` or scaling), overrides `size`.
    pub(crate) size_sp: Option<i32>,
    pub(crate) align: ParDecl,
    pub(crate) lengths: Lengths,
    pub(crate) lang: u8,
    pub(crate) lang_name: String,
    /// `\sloppy` (as `\@arrayparboxrestore` sets in every parbox, minipage, float and
    /// footnote): `\tolerance` 9999 and `\emergencystretch` 3em.
    pub(crate) sloppy: Option<Scaled>,
    /// Colour stack bookkeeping and colortbl settings (SPEC §5.9).
    pub(crate) color: color::ColorState,
}

/// The length registers of a [`State`], shared copy-on-write between a group and the
/// groups it opens: every group clones its state, and most groups set no length, so
/// a clone shares the map and the first write in a group copies it (`DerefMut`).
/// The map's hash is kept with it until it changes (a layout's checkpoints hash the
/// state often, SPEC §7).
#[derive(Clone, Debug, Default)]
pub(crate) struct Lengths(Arc<(BTreeMap<String, Glue>, std::sync::OnceLock<u64>)>);

impl Lengths {
    fn new(map: BTreeMap<String, Glue>) -> Lengths {
        Lengths(Arc::new((map, std::sync::OnceLock::new())))
    }
}

impl std::ops::Deref for Lengths {
    type Target = BTreeMap<String, Glue>;
    fn deref(&self) -> &Self::Target {
        &self.0 .0
    }
}

impl std::ops::DerefMut for Lengths {
    fn deref_mut(&mut self) -> &mut Self::Target {
        let inner = Arc::make_mut(&mut self.0);
        inner.1 = std::sync::OnceLock::new();
        &mut inner.0
    }
}

impl std::hash::Hash for Lengths {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        let h = self.0 .1.get_or_init(|| {
            use std::hash::Hasher as _;
            let mut d = std::collections::hash_map::DefaultHasher::new();
            self.0 .0.hash(&mut d);
            d.finish()
        });
        state.write_u64(*h);
    }
}

/// A vertical list under construction (with `\prevdepth`).
#[derive(Clone, Debug, Default)]
pub struct VList {
    pub(crate) items: Vec<VItem>,
    pub(crate) prev_depth: Option<Scaled>,
}

/// An instruction of the typesetter to its own page builder and post-passes, carried
/// through the layout IR as a `Whatsit::Marker` whose id indexes `Engine::markers`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageMarker {
    /// `\pagestyle` (`this_page`: `\thispagestyle`).
    PageStyle {
        /// The style name.
        style: String,
        /// Only the page this lands on.
        this_page: bool,
    },
    /// `\pagenumbering{style}`: numbers restart at 1 in this style.
    PageNumbering(String),
    /// `\setcounter{page}{n}`: the number of the page this lands on.
    SetPage(i32),
    /// No top floats on the page this lands on (after a title or a chapter head).
    NoTopFloats,
    /// wrapfig's `\WF@putfigmaybe`: break the page here if the figure (`size`) does
    /// not fit and less than `min_room` is left.
    WrapFigure {
        /// The figure's height plus depth.
        size: Scaled,
        /// The least room worth starting the figure in.
        min_room: Scaled,
    },
    /// The glue after this fills with aligned dot leaders (TOC lines).
    Leaders,
    /// `\pagecolor` (`None`: `\nopagecolor`): the background of the page this lands on
    /// and the following ones (SPEC §5.9).
    PageColor(Option<folio_layout::Color>),
    /// beamer covered material starts (`Some`) or ends (SPEC §5.10.2); the slide's own
    /// pass reads it.
    Cover(Option<crate::packages::beamer::Cover>),
    /// An `overlay` TikZ picture (index into `Engine::tikz_overlays`): drawn when its
    /// page is composed, relative to its place there (SPEC §5.11).
    TikzOverlay(usize),
    /// wallpaper.sty: an image behind the page this lands on (and, `persistent`, the
    /// following ones) (SPEC §5.8).
    Wallpaper(Box<Wallpaper>),
    /// `\ClearWallPaper`: no persistent wallpaper from the page this lands on.
    ClearWallpaper,
    /// Deferred content (ADR-0018; index into `Engine::deferred`): material that
    /// depends on a page value but changes no geometry, set after pagination with the
    /// page values the layout itself found (`Engine::fill_deferred`), so it is no
    /// page-value read (SPEC §7).
    Deferred(usize),
}

/// A wallpaper image (wallpaper.sty, SPEC §5.8): drawn behind the page's material at a
/// corner (`LL`, `UL`, `LR`, `UR`) or the centre (`Center`) of the paper.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wallpaper {
    /// The image.
    pub image: folio_layout::ImageId,
    /// Its width on the page.
    pub width: Scaled,
    /// Its height on the page.
    pub height: Scaled,
    /// Where on the paper.
    pub corner: String,
    /// Every page until `\ClearWallPaper` (else only the page it lands on).
    pub persistent: bool,
}

/// Material set after pagination (ADR-0018): its marker is in an hlist whose geometry
/// it does not change.
#[derive(Clone, Debug)]
pub(crate) enum Deferred {
    /// The page number of `anchor` (a contents line's, in its `\@pnumwidth` box),
    /// typeset in `state`, a link to the anchor when `link`. The marker is replaced by
    /// the number and the box packed again to its width.
    Page {
        anchor: String,
        link: bool,
        state: State,
    },
    /// The side of a margin note whose text is the same on both sides (SPEC §5.4): the
    /// kern after the marker becomes `left` on the page side that puts the note in the
    /// left margin (`reverse` xor an even page of `anchor`), else `right`.
    MarginSide {
        anchor: String,
        reverse: bool,
        left: Scaled,
        right: Scaled,
    },
}

/// An item of a vertical list: a layout node, or (main list only) a float or a page
/// control marker.
#[derive(Clone, Debug)]
pub enum VItem {
    /// A layout node.
    N(LNode),
    /// A float (index into the engine's float table).
    Float(usize),
    /// `\clearpage` (0), `\cleardoublepage` (1: a blank page in the current page
    /// style if the next page would be even), or 2: `\clearpage` plus an unconditional
    /// blank page in the `empty` style (`\@endpart` in two-sided books), or 3: a blank
    /// page if the next page would be odd (nextpage's `\cleartoevenpage`).
    Clear(u8),
    /// `\FloatBarrier`: [`VItem::Clear`] if floats wait on the bottom or deferred list.
    FloatBarrier,
    /// `\newgeometry` / `\restoregeometry`: the new geometry.
    Geometry(Box<Geometry>),
    /// `\enlargethispage`: the current page's goal and text block grow (SPEC §6.3).
    Enlarge(Scaled),
    /// `\onecolumn` (1) or `\twocolumn` (2) with the box of its optional argument
    /// (`\@topnewpage`, SPEC §6.3 item 5): the page is cleared first.
    Columns(u8, Option<BoxNode>),
    /// revtex's `\onecolumngrid` (1) / `\twocolumngrid` (2): the page so far is set
    /// above the new column mode, on the same page (SPEC §6.3 item 5).
    Grid(u8),
    /// A `multicols` region, split into columns by the page builder.
    MultiCol(Box<MultiColItem>),
    /// A `breakable` tcolorbox, split into framed parts where the pages end (SPEC §5.8).
    Tcb(Box<boxes::TcbBreak>),
}

/// The material of a `multicols` environment (SPEC §6.3 item 5).
#[derive(Clone, Debug)]
pub struct MultiColItem {
    /// Number of columns.
    pub n: u8,
    /// Column width.
    pub colw: Scaled,
    /// `\columnsep`.
    pub sep: Scaled,
    /// The width of the whole region (`\linewidth`).
    pub width: Scaled,
    /// The body, set at the column width.
    pub list: NodeList,
    /// Balance the last columns (`multicols`, not `multicols*`).
    pub balance: bool,
    /// The `\topskip` of the first columns when a chapter head starts the body
    /// (amsbook's `\global\topskip 7.5pc`: multicol splits both columns with it).
    pub first_top_skip: Option<Scaled>,
}

/// A typeset float waiting for placement.
#[derive(Debug, Clone)]
pub struct FloatBox {
    /// Kind (floats of one kind keep their order).
    pub kind: u8,
    /// The box (width `\columnwidth`, `\textwidth` if `wide`).
    pub vbox: BoxNode,
    /// A double-column float (`figure*` in two-column mode, floats.md §F.9).
    pub wide: bool,
    /// Placement flags.
    pub h: bool,
    /// `t`
    pub t: bool,
    /// `b`
    pub b: bool,
    /// `p`
    pub p: bool,
    /// `!`
    pub bang: bool,
    /// The float was in a paragraph (LaTeX's horizontal-mode `\@floatpenalty`).
    pub in_par: bool,
}

#[derive(Clone, Copy, Debug, Hash)]
pub(crate) enum CtxKind {
    Main,
    VBox,
    HBox,
}

#[derive(Clone, Debug)]
pub(crate) struct Ctx {
    kind: CtxKind,
    v: VList,
    par: Option<inline::Par>,
    /// `\linewidth`
    width: Scaled,
    /// `\@totalleftmargin`
    left: Scaled,
    /// footnotes collected in a minipage
    mp_footnotes: Vec<NodeList>,
    /// LaTeX's `\if@minipage`: a minipage before its first paragraph, where
    /// `\addvspace` and `\addpenalty` add nothing (`\@setminipage`; the first
    /// paragraph's `\everypar` clears it)
    mp_top: bool,
    /// `\@nobreak` after a heading
    nobreak: bool,
    /// `@endpe`: the paragraph after an environment is not indented unless a blank
    /// line intervenes
    endpe: bool,
    /// a run-in heading waiting for its paragraph
    runin: Option<Vec<HItem>>,
    /// list nesting: pending item label for the next paragraph
    label: Option<LNode>,
    /// list depth (for parameters)
    list_depth: u8,
    /// the first paragraph after a heading or label gets no indentation
    no_indent_next: bool,
    /// clubpenalty 10000 for the next paragraph (after a heading)
    club_next: bool,
}

impl Ctx {
    fn new(kind: CtxKind, width: Scaled, left: Scaled) -> Ctx {
        Ctx {
            kind,
            v: VList::default(),
            par: None,
            width,
            left,
            mp_footnotes: Vec::new(),
            mp_top: false,
            nobreak: false,
            endpe: false,
            runin: None,
            label: None,
            list_depth: 0,
            no_indent_next: false,
            club_next: false,
        }
    }
}

/// [`Engine::image`]'s results by name: the image (`None`: not drawn) and its size.
pub(crate) type ImageCache =
    BTreeMap<String, Option<(Option<folio_layout::ImageId>, Scaled, Scaled)>>;

/// The result of one layout iteration.
#[derive(Debug)]
pub struct Laid {
    /// Pages ready for the PDF writer.
    pub pages: Vec<folio_layout::PageBox>,
    /// Page of every anchor and label seen.
    pub refs: PageRefs,
    /// The keys of the previous iteration's [`PageRefs`] this iteration read: its
    /// layout depends on the previous page numbers only through these (§7).
    pub ref_reads: std::collections::BTreeSet<String>,
    /// The links to `\ref` targets (`Engine::ref_target`): the link to
    /// `\u{1}<n>` goes to entry `n`'s first anchor if the final page values place it
    /// (have its key), else to its second ([`crate::Resolved::link_dests`]).
    pub link_dests: Vec<(String, String)>,
    /// Fonts used.
    pub fonts: FontStore,
    /// Images used.
    pub images: folio_pdf::ImageStore,
    /// Bookmarks.
    pub outlines: Vec<folio_pdf::Outline>,
    /// Diagnostics of the layout stage.
    pub diags: Vec<Diagnostic>,
    /// What the next iteration needs to start where this one's page reads changed
    /// (SPEC §7 "Incremental re-layout"); `None` when nothing read a page value.
    pub history: Option<Box<relayout::History>>,
}

/// The layout engine.
pub struct Engine<'a> {
    pub(crate) doc: &'a Document,
    pub(crate) ast: &'a Ast,
    pub(crate) resolver: &'a dyn FileResolver,
    pub(crate) opts: LayoutOptions,
    /// Read only through [`Engine::page_of`], which records the key in `ref_reads`.
    refs: &'a PageRefs,
    ref_reads: std::cell::RefCell<std::collections::BTreeSet<String>>,
    /// The body node being set (`Document::body` index; its length while the pages are
    /// built) and every page value read with the node that read it (SPEC §7).
    top: std::cell::Cell<usize>,
    read_log: std::cell::RefCell<Vec<(usize, String)>>,
    /// [`Laid::link_dests`] so far.
    link_dests: std::cell::RefCell<Vec<(String, String)>>,
    pub(crate) fonts: FontStore,
    nfss: Nfss,
    font_cache: BTreeMap<(String, String, String, String, i32), Option<FontId>>,
    /// [`Engine::font`]'s results by the state's axes: the text font is asked for on
    /// every word, and its resolution (family names, NFSS substitution) only depends on
    /// these and on the document's settings, which do not change while typesetting.
    text_fonts: std::collections::HashMap<(Encoding, Family, Series, Shape, i32), FontId>,
    /// microtype (SPEC §6.2): the options if the package is loaded, the lists read,
    /// and the fonts already given their codes.
    pub(crate) mt_opts: Option<crate::microtype::MtOptions>,
    mt_cfg: crate::microtype::MtConfig,
    mt_done: std::collections::BTreeSet<FontId>,
    raw_cache: BTreeMap<(String, i32), Option<FontId>>,
    pub(crate) hyph: Hyphenator,
    langs: BTreeMap<String, u8>,
    pub(crate) images: folio_pdf::ImageStore,
    /// Shared with the layout's checkpoints until it grows (SPEC §7).
    image_cache: Arc<ImageCache>,
    /// Footnotes typeset so far (hyperref's `Hfootnote.<n>` destinations).
    pub(crate) footnotes: u32,
    pub(crate) diags: Vec<Diagnostic>,
    warned: std::collections::BTreeSet<String>,
    stack: Vec<State>,
    ctx: Vec<Ctx>,
    pub(crate) floats: Vec<FloatBox>,
    pub(crate) geom: Geometry,
    pub(crate) base_geom: Geometry,
    pub(crate) enc: Encoding,
    pub(crate) math: crate::math::MathCtx,
    pub(crate) par_override: Option<blocks::ParOverride>,
    pub(crate) icr_pending: bool,
    /// A `SyncTeX` point (`Node::Sync`) waiting for the text it precedes (SPEC §9.4).
    pub(crate) sync_pending: Option<u32>,
    pub(crate) cur_left_mark: String,
    pub(crate) pending_vspace: Vec<Glue>,
    /// The dot box of the pending TOC leaders: font, width, padding, and the
    /// [`PageMarker::Leaders`] that marks the glue to fill.
    pub(crate) leader_box: Option<(FontId, Scaled, Scaled, folio_layout::MarkerId)>,
    /// The table behind every `Whatsit::Marker` this engine made (ADR-0006).
    pub(crate) markers: Vec<PageMarker>,
    /// `overlay` TikZ pictures waiting for their page position (SPEC §5.11): the picture
    /// and the state it was read in; a [`PageMarker::TikzOverlay`] marks the place.
    pub(crate) tikz_overlays: Vec<(crate::packages::tikz::Picture, State)>,
    /// The deferred material (ADR-0018); a [`PageMarker::Deferred`] marks its place.
    pub(crate) deferred: Vec<Deferred>,
    pub(crate) pending_parfill: Option<Glue>,
    pub(crate) pending_floats: Vec<usize>,
    /// An active `wrapfigure` (SPEC §5.8).
    pub(crate) wrap: Option<boxes::WrapState>,
    pub(crate) resume_after_display: bool,
    /// The next vertical list built is a float's body (`Engine::float_vlist`).
    pub(crate) float_top: bool,
    /// The paragraph being ended is interrupted by a display: its widow line takes
    /// `\displaywidowpenalty` (TeX's `line_break(display_widow_penalty)`, §1145).
    pub(crate) before_display: bool,
    /// The paragraph a display interrupted had `\clubpenalty` 10000 (it started after a
    /// heading): TeX resumes it after the display without `\everypar`, so its
    /// continuation keeps that club penalty.
    pub(crate) resume_club: bool,
    /// The column width of a `listings` listing with fixed columns being set (SPEC §5.8).
    pub(crate) lst_cell: Option<Scaled>,
    pub(crate) clear_single: bool,
    /// The number of columns (1, or 2 after `\twocolumn`; SPEC §6.3 item 5).
    pub(crate) cols: u8,
    /// Nesting depth of `multicols` bodies being set.
    pub(crate) in_multicol: u8,
    /// varioref's `\c@vrcnt`: the `\vref`/`\vpageref` calls typeset so far
    /// (`\reftextvario` alternates on it).
    pub(crate) vrcnt: u32,
    /// A chapter head at the start of a `multicols` body set `\topskip` (amsbook).
    pub(crate) multicol_topskip: Option<Scaled>,
    /// Margin notes set so far (their anchors, `@mp<n>`).
    pub(crate) margin_notes: u32,
    /// The beamer slide being set: its section, subsection and frame (SPEC §5.10).
    pub(crate) beamer_slide: Option<(Option<usize>, Option<usize>, u32)>,
    /// The page of an `allowframebreaks` frame being set (1-based).
    pub(crate) beamer_cont: Option<u32>,
}

impl std::fmt::Debug for Engine<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine").finish_non_exhaustive()
    }
}

struct Env<'e, 'a> {
    e: &'e Engine<'a>,
    em: Scaled,
    ex: Scaled,
}

impl LengthEnv for Env<'_, '_> {
    fn register(&self, name: &str) -> Option<Glue> {
        self.e.register(name)
    }
    fn em(&self) -> Scaled {
        self.em
    }
    fn ex(&self) -> Scaled {
        self.ex
    }
}

pub(crate) fn quiet() -> PackParams {
    PackParams {
        badness: 10_000,
        fuzz: Scaled::MAX_DIMEN,
        overfull_rule: Scaled::ZERO,
    }
}

pub(crate) fn hbox_nat(list: NodeList) -> BoxNode {
    hpack(list, PackSpec::Natural, &quiet()).node
}

pub(crate) fn hbox_to(list: NodeList, w: Scaled) -> BoxNode {
    hpack(list, PackSpec::Exactly(w), &quiet()).node
}

pub(crate) fn vbox_nat(list: NodeList) -> BoxNode {
    vpack(list, PackSpec::Natural, Scaled::MAX_DIMEN, &quiet()).node
}

/// A margin note (its row and first-line height in a [`pages::MARGIN`] insert) as a
/// box of no size after a line of depth `depth`: the note's first baseline is the
/// line's (SPEC §5.4).
pub(crate) fn margin_box(ins: folio_layout::Insert, depth: Scaled) -> LNode {
    let mut list = vec![LNode::kern(-(depth + ins.height))];
    list.extend(ins.list);
    LNode::VList(Arc::new(BoxNode {
        list,
        ..BoxNode::default()
    }))
}

impl<'a> Engine<'a> {
    /// A new engine for one layout iteration.
    pub fn new(
        doc: &'a Document,
        ast: &'a Ast,
        resolver: &'a dyn FileResolver,
        opts: LayoutOptions,
        refs: &'a PageRefs,
    ) -> Engine<'a> {
        let enc = if doc.settings.encoding == "T1" {
            Encoding::T1
        } else {
            Encoding::OT1
        };
        let base = class::class_geometry(&doc.class);
        let mut e = Engine {
            doc,
            ast,
            resolver,
            opts,
            refs,
            ref_reads: Default::default(),
            top: std::cell::Cell::new(0),
            read_log: Default::default(),
            link_dests: Default::default(),
            fonts: FontStore::new(),
            nfss: Nfss::with_size_macros(
                doc.settings
                    .names
                    .get("Hv@scale")
                    .map(|f| ("Hv@@scale".to_string(), format!("s*[{}]", f.trim())))
                    .into_iter()
                    // beramono's `scaled` for t1fvm.fd
                    .chain(
                        doc.settings
                            .names
                            .get("fvm@Scale")
                            .map(|f| ("fvm@@Scale".to_string(), format!("s*[{}]", f.trim()))),
                    )
                    // the autoinst .fd files (libertine, biolinum): no scaling unless set
                    .chain(
                        ["LinuxLibertineT@@scale", "LinuxBiolinumT@@scale"]
                            .iter()
                            .map(|m| ((*m).to_string(), String::new())),
                    )
                    .collect(),
            ),
            font_cache: BTreeMap::new(),
            text_fonts: std::collections::HashMap::new(),
            mt_opts: doc
                .settings
                .packages
                .get("microtype")
                .map(|o| crate::microtype::MtOptions::from_options(o))
                .filter(|o| o.protrusion || o.expansion),
            mt_cfg: crate::microtype::MtConfig::default(),
            mt_done: std::collections::BTreeSet::new(),
            raw_cache: BTreeMap::new(),
            hyph: Hyphenator::new(LcCodes::ascii()),
            langs: BTreeMap::new(),
            images: folio_pdf::ImageStore::new(),
            image_cache: Arc::default(),
            footnotes: 0,
            diags: Vec::new(),
            warned: std::collections::BTreeSet::new(),
            stack: vec![State {
                family: default_family(&doc.settings.names),
                series: Series::Medium,
                shape: Shape::Upright,
                size: Size::Normal,
                size_sp: None,
                align: ParDecl::Justified,
                lengths: Lengths::default(),
                lang: 0,
                lang_name: "english".into(),
                sloppy: None,
                color: color::ColorState::default(),
            }],
            ctx: Vec::new(),
            floats: Vec::new(),
            geom: base.clone(),
            base_geom: base,
            enc,
            math: crate::math::MathCtx::default(),
            par_override: None,
            icr_pending: false,
            sync_pending: None,
            cur_left_mark: String::new(),
            pending_vspace: Vec::new(),
            leader_box: None,
            markers: Vec::new(),
            tikz_overlays: Vec::new(),
            deferred: Vec::new(),
            pending_parfill: None,
            pending_floats: Vec::new(),
            wrap: None,
            resume_after_display: false,
            float_top: false,
            before_display: false,
            resume_club: false,
            lst_cell: None,
            clear_single: false,
            cols: if doc.class.twocolumn { 2 } else { 1 },
            in_multicol: 0,
            vrcnt: 0,
            multicol_topskip: None,
            margin_notes: 0,
            beamer_slide: None,
            beamer_cont: None,
        };
        if e.enc == Encoding::T1 {
            // T1 needs the EC/cm-super (or Latin Modern) TFMs; without them, OT1
            let probe = if doc.settings.lmodern {
                "ec-lmr10.tfm"
            } else {
                "ecrm1000.tfm"
            };
            if resolver.find(probe, folio_layout::FileKind::Tfm).is_none() {
                e.diags.push(Diagnostic::new(
                    codes::DOC_FONT_SUBST,
                    format!("T1 fonts (`{probe}`) not found; falling back to OT1 encoding"),
                ));
                e.enc = Encoding::OT1;
            }
        }
        let mut lc = LcCodes::ascii();
        for (c, ch, up) in crate::encoding::lc_entries(enc) {
            lc.set(c, ch, up);
        }
        e.hyph.lc_codes = lc;
        // geometry package
        let gopts = doc.settings.geometry.clone();
        if !gopts.is_empty() || doc.settings.packages.contains_key("geometry") {
            let g = e.apply_geometry(&gopts);
            e.geom = g.clone();
            e.base_geom = g;
        }
        if let Some(b) = doc.settings.beamer.as_deref() {
            // a slide is the whole paper (SPEC §5.10.1)
            let (pw, ph) = b.paper;
            let cm = Scaled::parse("1cm").unwrap_or_default();
            let g = Geometry {
                paper_width: pw,
                paper_height: ph,
                text_width: pw - cm.mul_int(2),
                text_height: ph,
                odd_left: Scaled::ZERO,
                even_left: Scaled::ZERO,
                top: Scaled::ZERO,
                head_height: Scaled::ZERO,
                head_sep: Scaled::ZERO,
                foot_skip: Scaled::ZERO,
            };
            e.geom = g.clone();
            e.base_geom = g;
        }
        if let Some((m, head, foot)) = &doc.settings.fullpage {
            // fullpage.sty: the block inside equal margins, less the head and foot; set
            // before the preamble's `\setlength`s, which come after the package
            // (`\addtolength{\textheight}{0.8in}`)
            let m = e.dimen_of(m);
            let g = &mut e.geom;
            if !head {
                g.head_height = Scaled::ZERO;
                g.head_sep = Scaled::ZERO;
            }
            if !foot {
                g.foot_skip = Scaled::ZERO;
            }
            g.text_width = g.paper_width - m.mul_int(2);
            g.odd_left = m;
            g.even_left = m;
            g.text_height =
                g.paper_height - g.head_height - g.head_sep - g.foot_skip - m.mul_int(2);
            g.top = m;
            e.base_geom = e.geom.clone();
        }
        e.init_lengths();
        if doc.class.family == crate::tree::ClassFamily::Memoir
            && !doc.settings.memoir_layout.is_empty()
            && !doc.settings.packages.contains_key("geometry")
        {
            // memoir's \settypeblocksize .. \checkandfixthelayout (SPEC §5.7)
            let mut g = e.geom.clone();
            let (fsize, bskip) = class::size_table(doc.class.size)[Size::Normal.index()];
            let top_skip = Scaled(fsize.0 / 65536 * 65536);
            let mut ev = |s: &str| {
                let g = e.glue_of(s);
                Some(g.width)
            };
            crate::packages::bookclass::memoir_layout(
                &mut g,
                &doc.settings.memoir_layout,
                &mut ev,
                top_skip,
                bskip,
                doc.class.twoside,
            );
            e.geom = g.clone();
            e.base_geom = g;
        }
        let lang = doc.settings.language.clone();
        e.set_language(&lang);
        // `\hyphenation` exceptions of the class (amsart's list: `@hyphenation`) and
        // the document, for the main language (TeX's `\language` in the preamble)
        let n = e.st().lang;
        let class = if doc.class.family == crate::tree::ClassFamily::Ams {
            Some(crate::classes::AMS_HYPHENATION)
        } else {
            doc.settings.names.get("@hyphenation").map(String::as_str)
        };
        if let Some(p) = e.hyph.language_mut(n) {
            let words = class.into_iter().flat_map(str::split_whitespace);
            for w in words.chain(doc.settings.hyphenation.iter().map(String::as_str)) {
                p.add_exception(w);
            }
        }
        e
    }

    fn apply_geometry(&mut self, opts: &[(String, String)]) -> Geometry {
        let base = class::class_geometry(&self.doc.class);
        let mut parsed = Vec::new();
        for (k, v) in opts {
            parsed.push((k.clone(), v.clone()));
        }
        let ev = |s: &str| -> Option<Scaled> {
            let s = s.trim();
            Scaled::parse(s).or_else(|| s.parse::<f64>().ok().map(|_| Scaled::ZERO))
        };
        class::apply_geometry(&base, &parsed, self.doc.class.twoside, &ev)
    }

    fn init_lengths(&mut self) {
        let size = self.doc.class.size;
        let mut l = BTreeMap::new();
        let em = |n: i32| Scaled::pt(10).xn_over_d(n, 1000);
        let _ = em;
        l.insert(
            "parindent".into(),
            Glue::fixed(class::par_indent(size, self.doc.class.twocolumn)),
        );
        l.insert(
            "parskip".into(),
            Glue::new(Scaled::ZERO, Scaled::pt(1), Scaled::ZERO),
        );
        if self.doc.settings.parskip {
            l.insert("parindent".into(), Glue::fixed(Scaled::ZERO));
            // parskip.sty: .5\baselineskip plus 2pt
            let (_, b) = class::size_table(size)[Size::Normal.index()];
            l.insert(
                "parskip".into(),
                Glue::new(b.div_int(2), Scaled::pt(2), Scaled::ZERO),
            );
        }
        l.insert("tabcolsep".into(), Glue::fixed(Scaled::pt(6)));
        l.insert("arraycolsep".into(), Glue::fixed(Scaled::pt(5)));
        l.insert("arrayrulewidth".into(), Glue::fixed(class::pt("0.4")));
        l.insert("doublerulesep".into(), Glue::fixed(Scaled::pt(2)));
        l.insert("fboxsep".into(), Glue::fixed(Scaled::pt(3)));
        l.insert("fboxrule".into(), Glue::fixed(class::pt("0.4")));
        l.insert("columnsep".into(), Glue::fixed(Scaled::pt(10)));
        // the classes' `\labelsep .5em`, set at class load in Computer Modern of the
        // normal size (cmr10 at 10 and 10.95pt, cmr12 at 12pt; pdflatex probes)
        let labelsep = match size {
            11 => class::pt("5.475"),
            12 => class::pt("5.87494"),
            n => Scaled::pt(i32::from(n)).div_int(2),
        };
        l.insert("labelsep".into(), Glue::fixed(labelsep));
        l.insert("unitlength".into(), Glue::fixed(Scaled::pt(1)));
        l.insert("fill".into(), Glue::fill());
        l.insert("stretch".into(), Glue::fill());
        l.insert("z@".into(), Glue::fixed(Scaled::ZERO));
        l.insert("p@".into(), Glue::fixed(Scaled::pt(1)));
        l.insert("abovecaptionskip".into(), Glue::fixed(Scaled::pt(10)));
        l.insert("belowcaptionskip".into(), Glue::fixed(Scaled::ZERO));
        l.insert(
            "smallskipamount".into(),
            Glue::new(Scaled::pt(3), Scaled::pt(1), Scaled::pt(1)),
        );
        l.insert(
            "medskipamount".into(),
            Glue::new(Scaled::pt(6), Scaled::pt(2), Scaled::pt(2)),
        );
        l.insert(
            "bigskipamount".into(),
            Glue::new(Scaled::pt(12), Scaled::pt(4), Scaled::pt(4)),
        );
        l.insert("extrarowheight".into(), Glue::fixed(Scaled::ZERO));
        if self.doc.class.family == crate::tree::ClassFamily::Ams {
            // amsart/amsbook's `\@adjustvertspacing`: the skips from `.7\baselineskip`,
            // display skips `\medskipamount` (short: 0pt above, the width of
            // `\smallskipamount` below, both with its stretch), `\jot` a quarter
            // `\baselineskip` (SPEC §5.7)
            let (small, med, big) = class::ams_skips(size);
            l.insert("smallskipamount".into(), small);
            l.insert("medskipamount".into(), med);
            l.insert("bigskipamount".into(), big);
            l.insert("abovedisplayskip".into(), med);
            l.insert("belowdisplayskip".into(), med);
            // `\advance\abovedisplayshortskip-1\abovedisplayskip` subtracts the width
            // only (a skip times a factor is a dimen): the stretch stays
            let short = Glue::new(Scaled::ZERO, med.stretch, Scaled::ZERO);
            l.insert("abovedisplayshortskip".into(), short);
            l.insert(
                "belowdisplayshortskip".into(),
                Glue::new(small.width, med.stretch, Scaled::ZERO),
            );
            l.insert(
                "jot".into(),
                Glue::fixed(class::ams_baselineskip(size).div_int(4)),
            );
        }
        self.stack[0].lengths = Lengths::new(l);
        if self.doc.class.twocolumn {
            // article.cls: \if@twocolumn \twocolumn \sloppy \flushbottom (SPEC §5.7)
            // (3em of the normal font: its quad, the two-column `\parindent`)
            let em = class::par_indent(size, true);
            self.stack[0].sloppy = Some(em.mul_int(3));
        }
        // preamble \setlength values
        let doc = self.doc;
        for (name, value, add) in &doc.settings.lengths {
            self.set_length(name, &value.0, *add);
        }
    }

    pub(crate) fn st(&self) -> &State {
        // the stack always has the document-level state at the bottom
        self.stack.last().unwrap_or(&self.stack[0])
    }

    pub(crate) fn st_mut(&mut self) -> &mut State {
        let n = self.stack.len() - 1;
        &mut self.stack[n]
    }

    /// Runs `f` in a saved state `st` (an `overlay` picture drawn at page composition).
    pub(crate) fn with_state<T>(&mut self, st: State, f: impl FnOnce(&mut Self) -> T) -> T {
        let n = self.stack.len();
        self.stack.push(st);
        let r = f(self);
        self.stack.truncate(n);
        r
    }

    pub(crate) fn push_state(&mut self) {
        let mut s = self.st().clone();
        s.color.pushes = 0;
        self.stack.push(s);
    }

    pub(crate) fn pop_state(&mut self) {
        if self.stack.len() > 1 {
            let old_lang = self.st().lang;
            let pushes = self.st().color.pushes;
            self.stack.pop();
            self.end_group_colors(pushes);
            if self.st().lang != old_lang {
                let l = self.st().lang;
                self.push_language_whatsit(l);
            }
        }
    }

    pub(crate) fn warn_once(&mut self, key: &str, msg: String) {
        if self.warned.insert(key.to_string()) {
            self.diags
                .push(Diagnostic::new(codes::DOC_UNSUPPORTED, msg));
        }
    }

    // ------------------------------------------------------------ fonts

    /// The current text size in sp.
    pub(crate) fn size_sp(&self) -> i32 {
        self.st().size_sp.unwrap_or_else(|| {
            let (sz, _) = class::sized(
                self.doc.class.size,
                self.st().size,
                &self.doc.settings.size_overrides,
            );
            sz.0
        })
    }

    /// The `\baselineskip` of the current size.
    pub(crate) fn baselineskip(&self) -> Glue {
        if let Some(g) = self.st().lengths.get("baselineskip") {
            return *g;
        }
        let (_, b) = class::sized(
            self.doc.class.size,
            self.st().size,
            &self.doc.settings.size_overrides,
        );
        // `\baselineskip\baselinestretch\baselineskip` (`\set@fontsize`): TeX's
        // `1.3\dimen` arithmetic (the fraction rounded to sp first), not a float product
        let stretch = self
            .doc
            .settings
            .names
            .get("baselinestretch")
            .map(|s| s.trim())
            .filter(|s| s.parse::<f64>().is_ok_and(|v| (v - 1.0).abs() > 1e-9));
        let b = match stretch {
            Some(s) => {
                let (int, frac) = s.split_once('.').unwrap_or((s, ""));
                crate::dims::apply_factor(b, false, int.parse().unwrap_or(0), frac)
            }
            None => b,
        };
        Glue::fixed(b)
    }

    /// The NFSS family of `\rmfamily`/`\sffamily`/`\ttfamily`: `\rmdefault`,
    /// `\sfdefault`, `\ttdefault` if the preamble (or a PSNFSS package) set them,
    /// else Computer Modern / Latin Modern (SPEC §5.3).
    fn family_name(&self, fam: Family) -> String {
        let key = match fam {
            Family::Roman => "rmdefault",
            Family::Sans => "sfdefault",
            Family::Mono => "ttdefault",
        };
        if let Some(v) = self.doc.settings.names.get(key) {
            let v = v.trim().trim_matches(|c| c == '{' || c == '}').trim();
            if !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                return v.to_string();
            }
        }
        self.cm_family_name(fam).to_string()
    }

    fn cm_family_name(&self, fam: Family) -> &'static str {
        let lm = self.doc.settings.lmodern;
        match (self.enc, fam, lm) {
            (Encoding::T1, Family::Roman, true) => "lmr",
            (Encoding::T1, Family::Sans, true) => "lmss",
            (Encoding::T1, Family::Mono, true) => "lmtt",
            (_, Family::Roman, _) => "cmr",
            (_, Family::Sans, _) => "cmss",
            (_, Family::Mono, _) => "cmtt",
        }
    }

    fn series_name(s: Series) -> &'static str {
        match s {
            Series::Medium => "m",
            Series::Bold => "bx",
        }
    }

    fn shape_name(s: Shape) -> &'static str {
        match s {
            Shape::Upright => "n",
            Shape::Italic => "it",
            Shape::Slanted => "sl",
            Shape::SmallCaps => "sc",
        }
    }

    /// Selects a font through NFSS.
    pub(crate) fn nfss_font(
        &mut self,
        enc: &str,
        fam: &str,
        series: &str,
        shape: &str,
        size: i32,
    ) -> Option<FontId> {
        let key = (
            enc.to_string(),
            fam.to_string(),
            series.to_string(),
            shape.to_string(),
            size,
        );
        if let Some(r) = self.font_cache.get(&key) {
            return *r;
        }
        let res = self
            .nfss
            .resolve(self.resolver, enc, fam, series, shape, size);
        let id = res.and_then(|r| {
            let id = self.raw_font(&r.tfm, r.size)?;
            self.fonts.get_mut(id).hyphen_char = r.hyphen_char;
            Some(id)
        });
        self.font_cache.insert(key, id);
        id
    }

    /// The class's interword glue (`Settings::interword`, `IEEEtran`'s `\@IEEEtunefonts`):
    /// `\fontdimen2` = nominal × size, `\fontdimen3` = (maximum − nominal) × size,
    /// `\fontdimen4` = (nominal − minimum) × size. Font dimensions are global in TeX,
    /// so the font keeps them wherever it is used (SPEC §5.7).
    fn tune_interword(&mut self, id: FontId, bold: bool, size: i32) {
        let Some(t) = self.doc.settings.interword else {
            return;
        };
        let (r, max, min) = if bold {
            (t[3], t[4], t[5])
        } else {
            (t[0], t[1], t[2])
        };
        let of = |k: u16| Scaled((f64::from(size) * f64::from(k) / 1000.0).round() as i32);
        let f = self.fonts.get_mut(id);
        if f.params.len() > 4 {
            f.params[2] = of(r);
            f.params[3] = of(max.saturating_sub(r));
            f.params[4] = of(r.saturating_sub(min));
        }
    }

    /// Loads a TFM by name at `size` sp.
    pub(crate) fn raw_font(&mut self, tfm: &str, size: i32) -> Option<FontId> {
        let key = (tfm.to_string(), size);
        if let Some(r) = self.raw_cache.get(&key) {
            return *r;
        }
        let id = self
            .fonts
            .load(self.resolver, tfm, FontSize::At(Scaled(size)))
            .ok();
        self.raw_cache.insert(key, id);
        id
    }

    /// The current text font.
    pub(crate) fn font(&mut self) -> FontId {
        let st = self.st();
        let key = (self.enc, st.family, st.series, st.shape, self.size_sp());
        if let Some(&id) = self.text_fonts.get(&key) {
            return id;
        }
        let id = self.resolve_text_font(key.1, key.2, key.3, key.4);
        self.text_fonts.insert(key, id);
        id
    }

    /// [`Engine::font`] uncached: NFSS, then substitution (warns once), then cmr10.
    fn resolve_text_font(
        &mut self,
        family: Family,
        series: Series,
        shape: Shape,
        size: i32,
    ) -> FontId {
        let enc = if self.enc == Encoding::T1 {
            "T1"
        } else {
            "OT1"
        };
        let fam_s = self.family_name(family);
        let fam = fam_s.as_str();
        let series = Self::series_name(series);
        let shape = Self::shape_name(shape);
        if let Some(id) = self.nfss_font(enc, fam, series, shape, size) {
            if family == Family::Roman && matches!(shape, "n" | "it") {
                self.tune_interword(id, series != "m", size);
            }
            self.apply_mt(id, enc, fam, series, shape, family != Family::Mono);
            return id;
        }
        // NFSS substitution (as LaTeX's \@subst@...): the other shape, the other
        // series, then the default family; never fatal (warning W0310)
        let roman_s = self.family_name(Family::Roman);
        let roman = roman_s.as_str();
        let cm = self.cm_family_name(Family::Roman);
        let tries: [(&str, &str, &str); 6] = [
            (fam, series, "n"),
            (fam, "m", "n"),
            (roman, series, shape),
            (roman, "m", "n"),
            (cm, series, shape),
            (cm, "m", "n"),
        ];
        for (f, se, sh) in tries {
            if let Some(id) = self.nfss_font(enc, f, se, sh, size) {
                let k = format!("subst:{enc}/{fam}/{series}/{shape}");
                if self.warned.insert(k) {
                    self.diags.push(Diagnostic::new(
                        codes::DOC_FONT_SUBST,
                        format!(
                            "font shape {enc}/{fam}/{series}/{shape} not available; using {enc}/{f}/{se}/{sh} instead"
                        ),
                    ));
                }
                return id;
            }
        }
        let k = "subst:last".to_string();
        if self.warned.insert(k) {
            self.diags.push(Diagnostic::new(
                codes::DOC_FONT_SUBST,
                format!(
                    "no font for {enc}/{fam}/{series}/{shape} at {}; using cmr10",
                    Scaled(size)
                ),
            ));
        }
        self.raw_font("cmr10", size)
            .or_else(|| self.raw_font("cmr10", Scaled::pt(10).0))
            .unwrap_or(FontId(0))
    }

    /// microtype's protrusion codes and expansion limits for a text font (SPEC §6.2).
    fn apply_mt(&mut self, id: FontId, enc: &str, fam: &str, series: &str, shape: &str, ex: bool) {
        let Some(o) = self.mt_opts else { return };
        if !self.mt_done.insert(id) {
            return;
        }
        let font = self.fonts.get_mut(id);
        self.mt_cfg
            .apply(self.resolver, o, font, enc, fam, series, shape, ex);
        if folio_layout::debug_var("FOLIO_DBG_MT") {
            let f = self.fonts.get(id);
            let codes = f.mt.as_deref().map_or(String::new(), |m| {
                (0..256u16)
                    .filter(|&c| m.code(c, 0) != 0 || m.code(c, 1) != 0)
                    .map(|c| format!("{c}:{},{}", m.code(c, 0), m.code(c, 1)))
                    .collect::<Vec<_>>()
                    .join(" ")
            });
            eprintln!("MT {enc}/{fam}/{series}/{shape} {} {codes}", f.name);
        }
    }

    /// The TS1 (textcomp) font matching the current font.
    pub(crate) fn ts1_font(&mut self) -> Option<FontId> {
        let (family, series, shape) = (self.st().family, self.st().series, self.st().shape);
        let size = self.size_sp();
        let fam = self.family_name(family);
        let fam = if fam.starts_with("cm") || fam.starts_with("lm") {
            // the TS1 families of Computer Modern / Latin Modern follow `lmodern`
            if self.doc.settings.lmodern {
                match family {
                    Family::Roman => "lmr",
                    Family::Sans => "lmss",
                    Family::Mono => "lmtt",
                }
            } else {
                match family {
                    Family::Roman => "cmr",
                    Family::Sans => "cmss",
                    Family::Mono => "cmtt",
                }
            }
            .to_string()
        } else {
            fam
        };
        self.nfss_font(
            "TS1",
            &fam,
            Self::series_name(series),
            Self::shape_name(shape),
            size,
        )
    }

    /// A math symbol font (`cmsy`, `cmmi`, ...) at the current size.
    pub(crate) fn symbol_font(&mut self, name: &str) -> Option<FontId> {
        let size = self.size_sp();
        if name == "pzd" {
            // pifont's \Pifont{pzd}: U/pzd with the current series and shape
            // (upzd.fd has only m/n, so NFSS substitutes silently, as LaTeX does)
            return self.nfss_font("U", "pzd", "m", "n", size);
        }
        let bold = self.st().series == Series::Bold;
        let (tfm, sz) = match name {
            "cmsy" => (if bold { "cmbsy10" } else { "cmsy10" }, size),
            "cmmi" => (if bold { "cmmib10" } else { "cmmi10" }, size),
            "cmex" => ("cmex10", size),
            "msam" => ("msam10", size),
            "msbm" => ("msbm10", size),
            _ => ("cmr10", size),
        };
        // the design sizes below 10pt exist for cmsy/cmmi
        let tfm = match (tfm, sz) {
            ("cmsy10", s) if s <= Scaled::pt(5).0 => "cmsy5".to_string(),
            ("cmsy10", s) if s <= Scaled::pt(7).0 => "cmsy7".to_string(),
            ("cmmi10", s) if s <= Scaled::pt(5).0 => "cmmi5".to_string(),
            ("cmmi10", s) if s <= Scaled::pt(7).0 => "cmmi7".to_string(),
            (t, _) => t.to_string(),
        };
        self.raw_font(&tfm, sz)
    }

    pub(crate) fn em_cached(&self) -> Scaled {
        Scaled(self.size_sp())
    }

    pub(crate) fn em(&mut self) -> Scaled {
        let f = self.font();
        self.fonts.get(f).quad()
    }

    pub(crate) fn ex(&mut self) -> Scaled {
        let f = self.font();
        self.fonts.get(f).x_height()
    }

    // ------------------------------------------------------------ lengths

    /// The class's `\marginparwidth` and `\marginparsep` (size1x.clo/bk1x.clo: the
    /// width is .5 (two-sided .6) of `\paperwidth − \textwidth`, less the separation
    /// and .8in (.4in), at most 2in, in whole points).
    fn class_marginpar(&self) -> (Scaled, Scaled) {
        let c = &self.doc.class;
        let sep = if c.twocolumn {
            10
        } else if c.name == "book" {
            7
        } else if c.size == 10 {
            11
        } else {
            10
        };
        let sep = Scaled::pt(sep);
        let d = self.geom.paper_width - self.geom.text_width;
        let inch = Scaled::parse("1in").unwrap_or_default();
        let w = if c.twoside {
            d.xn_over_d(6, 10) - sep - inch.xn_over_d(4, 10)
        } else {
            d.div_int(2) - sep - inch.xn_over_d(8, 10)
        };
        let w = w.min(inch.mul_int(2)).max(Scaled::ZERO);
        (Scaled::pt(w.0 >> 16), sep)
    }

    pub(crate) fn register(&self, name: &str) -> Option<Glue> {
        if let Some(g) = self.st().lengths.get(name) {
            return Some(*g);
        }
        let ctx = self.ctx.last();
        let g = &self.geom;
        let v = match name {
            "textwidth" => g.text_width,
            "linewidth" | "hsize" => ctx.map_or(g.text_width, |c| c.width),
            "columnwidth" if self.cols < 2 => ctx.map_or(g.text_width, |c| c.width),
            "columnwidth" => self.column_width(),
            "textheight" | "vsize" => g.text_height,
            "paperwidth" => g.paper_width,
            "paperheight" => g.paper_height,
            "headheight" => g.head_height,
            "headsep" => g.head_sep,
            "footskip" => g.foot_skip,
            "baselineskip" => self.baselineskip().width,
            "normalbaselineskip" => self.baselineskip().width,
            // memoir's \onelineskip: the \baselineskip of \normalsize
            "onelineskip" => {
                class::sized(
                    self.doc.class.size,
                    Size::Normal,
                    &self.doc.settings.size_overrides,
                )
                .1
            }
            "leftmargin" | "leftmargini" => self.em_cached().xn_over_d(25, 10),
            "parindent" => class::par_indent(self.doc.class.size, false),
            "topmargin" => {
                g.top - Scaled::parse("1in").unwrap_or_default() - self.offset("voffset")
            }
            "oddsidemargin" => {
                g.odd_left - Scaled::parse("1in").unwrap_or_default() - self.offset("hoffset")
            }
            "evensidemargin" => {
                g.even_left - Scaled::parse("1in").unwrap_or_default() - self.offset("hoffset")
            }
            "marginparwidth" => self.class_marginpar().0,
            "marginparsep" => self.class_marginpar().1,
            "footnotesep" => class::footnote_sep(self.doc.class.size),
            "jot" => Scaled::pt(3),
            // size1x.clo's \topskip: the base size
            "topskip" => Scaled::pt(i32::from(self.doc.class.size)),
            "maxdimen" => Scaled::MAX_DIMEN,
            "@pnumwidth" => class::pt("1.55").xn_over_d(self.em_cached().0, 65536),
            _ => return None,
        };
        Some(Glue::fixed(v))
    }

    /// Evaluates a length expression in the current state, `None` if folio cannot.
    pub(crate) fn try_glue_of(&mut self, s: &str) -> Option<Glue> {
        let f = self.font();
        let (em, ex) = (self.fonts.get(f).quad(), self.fonts.get(f).x_height());
        let env = Env { e: self, em, ex };
        dims::eval_glue(s, &env)
    }

    /// Evaluates a length expression in the current state.
    pub(crate) fn glue_of(&mut self, s: &str) -> Glue {
        if let Some(g) = self.try_glue_of(s) {
            g
        } else {
            if !s.trim().is_empty() {
                let k = format!("len:{s}");
                let msg = format!("cannot evaluate the length `{s}`; using 0pt");
                self.warn_once(&k, msg);
            }
            Glue::ZERO
        }
    }

    pub(crate) fn dimen_of(&mut self, s: &str) -> Scaled {
        self.glue_of(s).width
    }

    /// The `\sloppy` part of `\@arrayparboxrestore`.
    pub(crate) fn parbox_restore(&mut self) {
        let em = self.em();
        self.st_mut().sloppy = Some(em.mul_int(3));
        self.st_mut().lengths.remove("leftskip");
        self.st_mut().lengths.remove("rightskip");
    }

    /// `\hoffset`/`\voffset` (0pt unless set).
    fn offset(&self, name: &str) -> Scaled {
        self.stack[0]
            .lengths
            .get(name)
            .map_or(Scaled::ZERO, |g| g.width)
    }

    pub(crate) fn set_length(&mut self, name: &str, value: &str, add: bool) {
        if name == "@sloppy" {
            if value.trim() == "1" {
                let em = self.em();
                self.st_mut().sloppy = Some(em.mul_int(3));
            } else {
                self.st_mut().sloppy = None;
            }
            return;
        }
        let name = name.trim_start_matches('\\').to_string();
        // an assignment folio cannot evaluate leaves the register as it was (D-040):
        // `0pt` would be a worse guess (a `\textheight` of 0 sets a line per page)
        let Some(mut g) = self.try_glue_of(value) else {
            if !value.trim().is_empty() {
                let k = format!("len:{value}");
                let msg =
                    format!("cannot evaluate the length `{value}`; `\\{name}` keeps its value");
                self.warn_once(&k, msg);
            }
            return;
        };
        match name.as_str() {
            "textwidth" | "textheight" | "oddsidemargin" | "evensidemargin" | "topmargin"
            | "headheight" | "headsep" | "footskip" | "pdfpagewidth" | "pdfpageheight" => {
                let cur = self.register(&name).map_or(Scaled::ZERO, |x| x.width);
                let v = if add { cur + g.width } else { g.width };
                let inch = Scaled::parse("1in").unwrap_or_default();
                let (h, voff) = (self.offset("hoffset"), self.offset("voffset"));
                match name.as_str() {
                    "textwidth" => self.geom.text_width = v,
                    "textheight" => self.geom.text_height = v,
                    "oddsidemargin" => self.geom.odd_left = inch + h + v,
                    "evensidemargin" => self.geom.even_left = inch + h + v,
                    "topmargin" => self.geom.top = inch + voff + v,
                    "headheight" => self.geom.head_height = v,
                    "headsep" => self.geom.head_sep = v,
                    // pdfTeX's page size (`\paperheight` alone does not change it)
                    "pdfpagewidth" => self.geom.paper_width = v,
                    "pdfpageheight" => self.geom.paper_height = v,
                    _ => self.geom.foot_skip = v,
                }
                if name.starts_with("pdfpage") {
                    // the media box is the paper from now on (`typeset/pages.rs`)
                    self.stack[0]
                        .lengths
                        .insert("#pdfmedia".into(), Glue::fixed(Scaled(1)));
                }
                if self.ctx.is_empty() {
                    self.base_geom = self.geom.clone();
                }
                return;
            }
            "hoffset" | "voffset" => {
                // TeX's offsets of the page origin (SPEC §6.1): the margins move by the
                // change
                let cur = self.offset(&name);
                let v = if add { cur + g.width } else { g.width };
                let d = v - cur;
                if name == "hoffset" {
                    self.geom.odd_left += d;
                    self.geom.even_left += d;
                } else {
                    self.geom.top += d;
                }
                self.stack[0].lengths.insert(name, Glue::fixed(v));
                if self.ctx.is_empty() {
                    self.base_geom = self.geom.clone();
                }
                return;
            }
            _ => {}
        }
        if add {
            if let Some(cur) = self.register(&name) {
                g.width += cur.width;
                g.stretch += cur.stretch;
                g.shrink += cur.shrink;
            }
        }
        self.st_mut().lengths.insert(name, g);
    }

    // ------------------------------------------------------------ language

    pub(crate) fn set_language(&mut self, name: &str) {
        let lang = self.language_number(name);
        let st = self.st_mut();
        st.lang = lang;
        st.lang_name = name.to_string();
    }

    fn language_number(&mut self, name: &str) -> u8 {
        let canonical = Language::key(name);
        if let Some(&n) = self.langs.get(canonical) {
            return n;
        }
        let n = self.langs.len() as u8;
        let file = Language::from_babel(name).patterns();
        match Patterns::load(self.resolver, file) {
            Ok(p) => self.hyph.add_language(n, p),
            Err(_) => {
                self.warn_once(
                    &format!("hyph:{file}"),
                    format!("hyphenation patterns `{file}` not found"),
                );
            }
        }
        self.langs.insert(canonical.to_string(), n);
        n
    }

    pub(crate) fn hyphen_mins(&self) -> (u8, u8) {
        Language::from_babel(&self.st().lang_name).hyphen_mins()
    }

    fn push_language_whatsit(&mut self, lang: u8) {
        let (l, r) = self.hyphen_mins();
        if let Some(p) = self.cur_par() {
            p.items
                .push(HItem::Node(LNode::Whatsit(Box::new(Whatsit::Language {
                    lang,
                    left_min: l,
                    right_min: r,
                }))));
        }
    }

    // ------------------------------------------------------------ contexts

    fn ctx(&mut self) -> &mut Ctx {
        let n = self.ctx.len() - 1;
        &mut self.ctx[n]
    }

    pub(crate) fn cur_par(&mut self) -> Option<&mut inline::Par> {
        self.ctx.last_mut().and_then(|c| c.par.as_mut())
    }

    pub(crate) fn in_hbox(&self) -> bool {
        matches!(self.ctx.last().map(|c| &c.kind), Some(CtxKind::HBox))
    }

    /// `\columnwidth`: `\textwidth` in one column; in two,
    /// `(\textwidth - \columnsep) / 2` (LaTeX's `\twocolumn`, truncating).
    pub(crate) fn column_width(&self) -> Scaled {
        if self.cols < 2 {
            return self.geom.text_width;
        }
        let sep = self
            .stack
            .first()
            .and_then(|s| s.lengths.get("columnsep"))
            .map_or(Scaled::pt(10), |g| g.width);
        Scaled((self.geom.text_width - sep).0 / 2)
    }

    pub(crate) fn line_width(&self) -> Scaled {
        self.ctx.last().map_or(self.geom.text_width, |c| c.width)
    }

    pub(crate) fn left_margin(&self) -> Scaled {
        self.ctx.last().map_or(Scaled::ZERO, |c| c.left)
    }

    /// Appends a vertical node to the current vertical list.
    pub(crate) fn vpush(&mut self, n: LNode) {
        let c = self.ctx();
        if matches!(n, LNode::Rule(_)) {
            c.v.prev_depth = None;
        }
        c.v.items.push(VItem::N(n));
    }

    pub(crate) fn vitem(&mut self, it: VItem) {
        self.ctx().v.items.push(it);
    }

    /// Appends a box with interline glue (TeX §679).
    pub(crate) fn append_box(&mut self, b: BoxNode, bskip: Glue) {
        self.append_node(b.into_hlist(), bskip);
    }

    /// Appends a box (`HList` or `VList`) to the vertical list with interline glue
    /// (TeX §679).
    pub(crate) fn append_node(&mut self, b: LNode, bskip: Glue) {
        let (bh, bd) = match &b {
            LNode::HList(x) | LNode::VList(x) => (x.height, x.depth),
            _ => (Scaled::ZERO, Scaled::ZERO),
        };
        // `\lineskip` and `\lineskiplimit` (1pt and 0pt; IEEEtran: 0pt, acmart's limit
        // 1pt): the interline glue when the boxes would come closer than the limit
        let line_skip = self
            .register("lineskip")
            .unwrap_or(Glue::fixed(Scaled::pt(1)));
        let limit = self
            .register("lineskiplimit")
            .map_or(Scaled::ZERO, |g| g.width);
        let c = self.ctx();
        if let Some(pd) = c.v.prev_depth {
            let d = bskip.width - pd - bh;
            if d < limit {
                c.v.items
                    .push(VItem::N(LNode::glue_kind(line_skip, GlueKind::LineSkip)));
            } else {
                let mut g = bskip;
                g.width = d;
                c.v.items
                    .push(VItem::N(LNode::glue_kind(g, GlueKind::BaselineSkip)));
            }
        }
        c.v.prev_depth = Some(bd);
        c.v.items.push(VItem::N(b));
    }

    /// LaTeX's `\addvspace`: the larger of the last glue and `g`. `\lastskip` is any
    /// glue, also the `\belowdisplayskip` a display ends with.
    pub(crate) fn addvspace(&mut self, g: Glue) {
        let c = self.ctx();
        if c.mp_top {
            return;
        }
        let k = last_non_anchor(&c.v.items);
        if let Some(VItem::N(LNode::Glue(last))) = k.and_then(|k| c.v.items.get_mut(k)) {
            if matches!(
                last.kind,
                GlueKind::Normal | GlueKind::BelowDisplaySkip | GlueKind::BelowDisplayShortSkip
            ) {
                let l = last.spec;
                if l.width == Scaled::ZERO {
                    // `\ifdim\lastskip=\z@`: LaTeX's \addvspace adds the skip (only the
                    // natural widths are compared), keeping the last one's stretch and
                    // shrink (`\endtrivlist` can leave `0pt minus 1pt`)
                    c.v.items.push(VItem::N(LNode::glue(g)));
                    return;
                }
                if l.width < g.width {
                    last.spec = g;
                } else if g.width < Scaled::ZERO && l.width >= Scaled::ZERO {
                    last.spec.width = l.width + g.width;
                    last.spec.stretch = l.stretch + g.stretch;
                    last.spec.shrink = l.shrink + g.shrink;
                }
                return;
            }
        }
        if c.v.items.is_empty() && matches!(c.kind, CtxKind::VBox) {
            // \addvspace at the top of a box does nothing useful (\@noskipsec aside)
            c.v.items.push(VItem::N(LNode::glue(g)));
            return;
        }
        c.v.items.push(VItem::N(LNode::glue(g)));
    }

    /// LaTeX's `\addpenalty` (SPEC §5.8): after a skip `L` (`\lastskip` ≠ 0) it is
    /// `\vskip -(L+d) \penalty p \vskip d \vskip L`, `d` the `\prevdepth` (at most
    /// `\maxdepth`), so the page builder sees the break without the skip and the last
    /// line's depth, and a second `\addpenalty` right after it sees `d` (two list ends
    /// in a row); otherwise just the penalty.
    pub(crate) fn addpenalty(&mut self, p: i32) {
        // `\maxdepth`: a class module's, else size1x.clo's `.5\topskip` (as the page
        // builder's, `pages.rs::page_params`)
        let top = self
            .register("topskip")
            .map_or(Scaled::pt(i32::from(self.doc.class.size)), |x| x.width);
        let maxdepth = Some(
            self.register("maxdepth")
                .map_or(top.div_int(2), |g| g.width),
        );
        let c = self.ctx();
        if c.mp_top {
            return;
        }
        let k = last_non_anchor(&c.v.items);
        let last = k.and_then(|k| match &c.v.items[k] {
            VItem::N(LNode::Glue(g)) if g.spec.width != Scaled::ZERO => Some(*g),
            _ => None,
        });
        let (Some(k), Some(l)) = (k, last) else {
            c.v.items.push(VItem::N(LNode::Penalty(p)));
            return;
        };
        let mut d = c.v.prev_depth.unwrap_or_default();
        if let Some(m) = maxdepth {
            d = d.min(m);
        }
        let back = Glue {
            width: -(l.spec.width + d),
            stretch: -l.spec.stretch,
            shrink: -l.spec.shrink,
            ..l.spec
        };
        let mut seq = vec![VItem::N(LNode::glue(back)), VItem::N(LNode::Penalty(p))];
        if d != Scaled::ZERO {
            seq.push(VItem::N(LNode::glue(Glue::fixed(d))));
        }
        seq.push(VItem::N(LNode::Glue(l)));
        c.v.items.splice(k + 1..=k, seq);
    }

    pub(crate) fn vskip(&mut self, g: Glue) {
        self.vpush(LNode::glue(g));
    }

    // ------------------------------------------------------------ driver

    /// Runs one layout iteration.
    pub fn run(self) -> Laid {
        self.run_after(None)
    }

    /// Runs one layout iteration after `prev`, the previous iteration's history: the
    /// body is set again only from the last checkpoint before the first node whose page
    /// reads changed, and where the state meets the previous iteration's again the
    /// previous material is taken over (SPEC §7 "Incremental re-layout").
    pub fn run_after(mut self, prev: Option<Box<relayout::History>>) -> Laid {
        let doc = self.doc;
        let w = self.column_width();
        let mut main = Ctx::new(CtxKind::Main, w, Scaled::ZERO);
        // `\begin{document}` leaves `\prevdepth` at 0pt, as `\clearpage` does (SPEC §6.2);
        // revtex and one-column IEEEtran leave TeX's initial -1000pt (no interline glue
        // before the first line, after a `\vspace*` say)
        let ignore_depth =
            doc.class.name == "revtex4-2" || (doc.class.name == "IEEEtran" && !doc.class.twocolumn);
        main.v.prev_depth = if ignore_depth {
            None
        } else {
            Some(Scaled::ZERO)
        };
        self.ctx.push(main);
        let f = self.font();
        let _ = f;
        let n = doc.body.len();
        let mut plan = relayout::Plan::new(&self, prev, n);
        let mut i = plan.restart(&mut self);
        loop {
            if let Some(to) = plan.land(&mut self, i) {
                i = to;
            }
            plan.checkpoint(&mut self, i);
            if i >= n {
                break;
            }
            self.top.set(i);
            self.node(&doc.body[i]);
            plan.after_node(&self, i);
            i += 1;
        }
        self.top.set(n);
        self.flush_runin();
        self.par_end();
        let main = self.ctx.pop().map(|c| c.v.items).unwrap_or_default();
        let history = plan.finish(&self, &main);
        let (mut pages, refs) = pages::paginate(&mut self, main);
        self.fill_deferred(&mut pages, &refs);
        let outlines = crate::resolve::outlines(doc, &refs);
        Laid {
            pages,
            refs,
            ref_reads: self.ref_reads.into_inner(),
            link_dests: self.link_dests.into_inner(),
            fonts: self.fonts,
            images: self.images,
            outlines,
            diags: self.diags,
            history,
        }
    }

    /// Sets the deferred material (ADR-0018) into the boxes that hold its markers,
    /// with the page values `refs` of this layout, and packs each box again.
    fn fill_deferred(&mut self, pages: &mut [folio_layout::PageBox], refs: &PageRefs) {
        if self.deferred.is_empty() {
            return;
        }
        for p in pages {
            self.fill_list(&mut p.content.list, refs);
        }
    }

    fn fill_list(&mut self, list: &mut NodeList, refs: &PageRefs) {
        for n in list.iter_mut() {
            // boxes may be shared with the fixpoint's history: only those that hold a
            // marker are made unique
            if !self.has_deferred(n) {
                continue;
            }
            // a contents line or a margin note is an hlist, in vlists and inserts
            if let LNode::VList(v) = n {
                self.fill_list(&mut Arc::make_mut(v).list, refs);
                continue;
            }
            if let LNode::Insert(ins) = n {
                self.fill_list(&mut ins.list, refs);
                continue;
            }
            let LNode::HList(b) = n else { continue };
            let b = Arc::make_mut(b);
            let found = b
                .list
                .iter()
                .enumerate()
                .find_map(|(i, x)| Some((i, self.deferred_at(x)?)));
            let Some((i, k)) = found else {
                self.fill_list(&mut b.list, refs);
                continue;
            };
            let mut l = std::mem::take(&mut b.list);
            let shift = b.shift;
            match self.deferred[k].clone() {
                Deferred::Page {
                    anchor,
                    link,
                    state,
                } => {
                    let page = refs.get(&anchor).cloned().unwrap_or_default();
                    let text = vec![Node::Text(page)];
                    let body = if link {
                        vec![Node::Link {
                            target: format!("#{anchor}"),
                            body: text,
                        }]
                    } else {
                        text
                    };
                    let content = self.with_state(state, |e| e.hlist_of(&body));
                    l.splice(i..=i, content);
                    *b = hbox_to(l, b.width);
                }
                Deferred::MarginSide {
                    anchor,
                    reverse,
                    left,
                    right,
                } => {
                    let even = refs
                        .get(&anchor)
                        .and_then(|p| p.parse::<i64>().ok())
                        .is_some_and(|p| p % 2 == 0);
                    l.remove(i);
                    if let Some(k @ LNode::Kern(_)) = l.get_mut(i) {
                        *k = LNode::kern(if reverse == even { right } else { left });
                    }
                    *b = hbox_nat(l);
                }
            }
            b.shift = shift;
        }
    }

    /// Whether `n` is or holds a deferred marker.
    fn has_deferred(&self, n: &LNode) -> bool {
        match n {
            LNode::HList(b) | LNode::VList(b) => b.list.iter().any(|x| self.has_deferred(x)),
            LNode::Insert(ins) => ins.list.iter().any(|x| self.has_deferred(x)),
            _ => self.deferred_at(n).is_some(),
        }
    }

    /// The [`PageMarker::Deferred`] index of `n`, if it is one's marker.
    fn deferred_at(&self, n: &LNode) -> Option<usize> {
        let LNode::Whatsit(w) = n else { return None };
        let Whatsit::Marker(id) = **w else {
            return None;
        };
        if let Some(PageMarker::Deferred(k)) = self.markers.get(id.0 as usize) {
            Some(*k)
        } else {
            None
        }
    }

    /// Processes a node list in the current mode.
    pub(crate) fn nodes(&mut self, nodes: &[Node]) {
        for n in nodes {
            self.node(n);
        }
    }

    /// Processes nodes in a group (declarations end with it).
    pub(crate) fn group(&mut self, nodes: &[Node]) {
        self.push_state();
        self.nodes(nodes);
        self.pop_state();
    }

    pub(crate) fn font_decl(&mut self, d: FontDecl) {
        let default_fam = default_family(&self.doc.settings.names);
        let st = self.st_mut();
        match d {
            FontDecl::Family(f) => st.family = f,
            FontDecl::Series(s) => st.series = s,
            FontDecl::Shape(s) => st.shape = s,
            FontDecl::Size(s) => {
                st.size = s;
                st.size_sp = None;
                st.lengths.remove("baselineskip");
            }
            FontDecl::Exact { size, skip } => {
                st.size_sp = Some(size);
                st.lengths
                    .insert("baselineskip".into(), Glue::fixed(Scaled(skip)));
            }
            FontDecl::Normal => {
                st.family = default_fam;
                st.series = Series::Medium;
                st.shape = Shape::Upright;
            }
            FontDecl::Emph => {
                st.shape = if matches!(st.shape, Shape::Italic | Shape::Slanted) {
                    Shape::Upright
                } else {
                    Shape::Italic
                };
            }
        }
    }

    /// Typesets `nodes` as a horizontal box (LR mode).
    pub(crate) fn hbox_of(&mut self, nodes: &[Node]) -> BoxNode {
        let list = self.hlist_of(nodes);
        hbox_nat(list)
    }

    /// Typesets `nodes` as a horizontal list (LR mode).
    pub(crate) fn hlist_of(&mut self, nodes: &[Node]) -> NodeList {
        let w = self.line_width();
        let l = self.left_margin();
        self.ctx.push(Ctx::new(CtxKind::HBox, w, l));
        self.ctx().par = Some(inline::Par::new(false));
        self.group(nodes);
        let c = self.ctx.pop();
        let items = c.and_then(|c| c.par).map(|p| p.items).unwrap_or_default();
        inline::build_hlist(&self.fonts, items, false, self.doc.settings.french_spacing)
    }

    /// Typesets `nodes` as a vertical box of width `width` (a `\parbox`/`minipage`).
    /// Returns the list (not packed) and the minipage footnotes.
    /// A `\parbox` (or, `minipage`, a minipage: LaTeX's `\@iiiminipage` also sets
    /// `\textwidth` and `\columnwidth` to the box's width, SPEC §5.2).
    pub(crate) fn vlist_of(&mut self, nodes: &[Node], width: Scaled, minipage: bool) -> NodeList {
        self.vlist_with(nodes, width, true, minipage)
    }

    /// A float's body (`\@xfloat`): `\@parboxrestore`, and `\@floatboxreset`'s
    /// `\@setminipage`, so an `\addvspace` at its top (a `center`, a list) adds
    /// nothing; unlike a minipage, `\textwidth` and `\columnwidth` stay (SPEC §6.3).
    pub(crate) fn float_vlist(&mut self, nodes: &[Node], width: Scaled) -> NodeList {
        self.float_top = true;
        self.vlist_with(nodes, width, true, false)
    }

    /// A vertical list of `width`; `restore`: with `\@parboxrestore` (`\parbox`,
    /// minipage), else with the surrounding paragraph settings (`\vbox`).
    pub(crate) fn vlist_in(&mut self, nodes: &[Node], width: Scaled, restore: bool) -> NodeList {
        self.vlist_with(nodes, width, restore, false)
    }

    fn vlist_with(
        &mut self,
        nodes: &[Node],
        width: Scaled,
        restore: bool,
        minipage: bool,
    ) -> NodeList {
        let mut c = Ctx::new(CtxKind::VBox, width, Scaled::ZERO);
        c.list_depth = 0;
        c.mp_top = minipage || std::mem::take(&mut self.float_top);
        self.ctx.push(c);
        self.push_state();
        if minipage {
            for k in ["textwidth", "columnwidth"] {
                self.st_mut().lengths.insert(k.into(), Glue::fixed(width));
            }
        }
        if restore {
            // \@parboxrestore
            self.st_mut()
                .lengths
                .insert("parindent".into(), Glue::fixed(Scaled::ZERO));
            self.st_mut().lengths.insert("parskip".into(), Glue::ZERO);
            self.st_mut().align = ParDecl::Justified;
            self.parbox_restore();
        }
        self.nodes(nodes);
        self.par_end();
        self.pop_state();
        let c = self.ctx.pop();
        let Some(mut c) = c else { return Vec::new() };
        if minipage {
            // `\endminipage`: `\par\unskip` (a list's or verbatim's closing
            // `\addvspace` goes)
            if let Some(k) = last_non_anchor(&c.v.items) {
                if k + 1 == c.v.items.len() && matches!(c.v.items[k], VItem::N(LNode::Glue(_))) {
                    c.v.items.pop();
                }
            }
        }
        let mut list: NodeList =
            c.v.items
                .into_iter()
                .filter_map(|i| match i {
                    VItem::N(n) => Some(n),
                    _ => None,
                })
                .collect();
        if !c.mp_footnotes.is_empty() {
            // minipage footnotes go at the bottom of the box (\@mpfootins)
            list.push(LNode::glue(Glue::new(
                class::pt("10"),
                Scaled::pt(4),
                Scaled::pt(2),
            )));
            for f in c.mp_footnotes {
                list.extend(f);
            }
        }
        list
    }

    pub(crate) fn ctx_prev_depth(&self) -> Option<Scaled> {
        self.ctx.last().and_then(|c| c.v.prev_depth)
    }

    pub(crate) fn set_ctx_prev_depth(&mut self, d: Option<Scaled>) {
        if let Some(c) = self.ctx.last_mut() {
            c.v.prev_depth = d;
        }
    }

    /// Registers `m` in the marker table.
    pub(crate) fn marker_id(&mut self, m: PageMarker) -> folio_layout::MarkerId {
        let id = folio_layout::MarkerId(u32::try_from(self.markers.len()).unwrap_or(u32::MAX));
        self.markers.push(m);
        id
    }

    /// A `Whatsit::Marker` for `m`.
    pub(crate) fn marker(&mut self, m: PageMarker) -> LNode {
        let id = self.marker_id(m);
        LNode::Whatsit(Box::new(Whatsit::Marker(id)))
    }

    /// The marker `n` stands for, if it is one of this engine's markers.
    pub(crate) fn marker_of(&self, n: &LNode) -> Option<&PageMarker> {
        match n {
            LNode::Whatsit(w) => match &**w {
                Whatsit::Marker(id) => self.markers.get(id.0 as usize),
                _ => None,
            },
            _ => None,
        }
    }

    /// Records the page of an anchor (§7).
    pub(crate) fn anchor(&mut self, name: &str) {
        let w = LNode::Whatsit(Box::new(Whatsit::Dest {
            name: name.to_string(),
        }));
        if let Some(p) = self.cur_par() {
            p.items.push(HItem::Node(w));
        } else {
            self.vpush(w);
            // LaTeX's \@esphack in vertical mode: \if@nobreak\nobreak (after a heading)
            if self.ctx.last().is_some_and(|c| c.nobreak) {
                self.vpush(LNode::Penalty(10_000));
            }
        }
    }

    /// The page of an anchor from the previous iteration; the key is recorded in
    /// [`Laid::ref_reads`] (the only way the layout reads the previous page values).
    pub(crate) fn page_of(&self, anchor: &str) -> Option<String> {
        let mut reads = self.ref_reads.borrow_mut();
        if !reads.contains(anchor) {
            reads.insert(anchor.to_string());
        }
        let mut log = self.read_log.borrow_mut();
        let top = self.top.get();
        if log.last().is_none_or(|(t, k)| *t != top || k != anchor) {
            log.push((top, anchor.to_string()));
        }
        self.refs.get(anchor).cloned()
    }
}

/// graphicx's extension list for pdfTeX (`pdftex.def`'s `\DeclareGraphicsExtensions`).
const GRAPHICS_EXTENSIONS: [&str; 13] = [
    ".pdf", ".png", ".jpg", ".mps", ".jpeg", ".jbig2", ".jb2", ".PDF", ".PNG", ".JPG", ".JPEG",
    ".JBIG2", ".JB2",
];

/// Image lookup (SPEC §5.8, graphicx): a name without one of the graphics extensions is
/// tried with each of them in order, then with `.eps` (epstopdf); each name is looked for
/// in the document directories (`SearchDirs`), then in each `\graphicspath` entry relative
/// to them, and then on the TeX input path (the data trees). An EPS file is drawn from
/// epstopdf's `<name>-eps-converted-to.pdf` beside it when there is one; otherwise it
/// keeps the room of its `%%BoundingBox` and is not drawn (`None` image, D-210).
impl Engine<'_> {
    pub(crate) fn image(
        &mut self,
        path: &str,
        opts: &[(String, String)],
    ) -> Option<(Option<folio_layout::ImageId>, Scaled, Scaled)> {
        let get = |k: &str| {
            opts.iter()
                .find(|(a, _)| a == k)
                .map(|(_, v)| v.trim().to_string())
        };
        let page = get("page")
            .and_then(|p| p.parse::<u32>().ok())
            .filter(|&p| p > 0)
            .unwrap_or(1);
        let pbox = get("pagebox")
            .and_then(|b| folio_pdf::PdfBox::from_key(&b))
            .unwrap_or_default();
        let key = format!("{path}\u{0}{page}\u{0}{pbox:?}");
        if let Some(r) = self.image_cache.get(&key) {
            return *r;
        }
        let bases = self.opts.dirs.dirs();
        let mut dirs: Vec<std::path::PathBuf> = bases.to_vec();
        for g in &self.doc.settings.graphics_path {
            dirs.extend(bases.iter().map(|b| b.join(g)));
        }
        let has_ext = GRAPHICS_EXTENSIONS.iter().any(|e| {
            path.len() > e.len() && path.to_ascii_lowercase().ends_with(&e.to_ascii_lowercase())
        });
        let names: Vec<String> = if has_ext {
            vec![path.to_string()]
        } else {
            GRAPHICS_EXTENSIONS
                .iter()
                .map(|e| format!("{path}{e}"))
                .chain([path.to_string(), format!("{path}.eps")])
                .collect()
        };
        let found = names.iter().find_map(|n| {
            dirs.iter()
                .map(|d| d.join(n))
                .find(|p| p.is_file())
                .or_else(|| {
                    let p = std::path::Path::new(n);
                    if p.is_absolute() {
                        return None;
                    }
                    self.resolver.find(n, folio_layout::FileKind::Tex)
                })
        });
        let missing = found.is_none();
        // epstopdf (SPEC §5.8, D-210): the converted PDF beside the EPS file, else the
        // EPS file's bounding box as an empty box
        let mut eps_room = None;
        let found = found.and_then(|p| {
            if !p
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("eps") || e.eq_ignore_ascii_case("ps"))
            {
                return Some(p);
            }
            let stem = p.file_stem()?.to_string_lossy().into_owned();
            let ext = p.extension()?.to_string_lossy().into_owned();
            let conv = p.with_file_name(format!("{stem}-{ext}-converted-to.pdf"));
            if conv.is_file() {
                return Some(conv);
            }
            eps_room = std::fs::read(&p).ok().and_then(|d| eps_bounding_box(&d));
            if eps_room.is_none() {
                self.diags.push(Diagnostic::new(
                    codes::DOC_IMAGE,
                    format!("`{path}`: no %%BoundingBox in the EPS file"),
                ));
            }
            None
        });
        if let Some((w, h)) = eps_room {
            self.warn_once(
                &format!("eps:{path}"),
                format!(
                    "EPS image `{path}` is not drawn (no PostScript interpreter, D-210); \
                     its bounding box is left empty"
                ),
            );
            let r = Some((None, w, h));
            Arc::make_mut(&mut self.image_cache).insert(key, r);
            return r;
        }
        let r = found.and_then(|p| match self.images.add_page(p, page, pbox) {
            Ok((i, info)) => {
                let (w, h) = info.natural_size();
                Some((Some(i), w, h))
            }
            Err(e) => {
                self.diags
                    .push(Diagnostic::new(codes::DOC_IMAGE, format!("`{path}`: {e}")));
                None
            }
        });
        if missing {
            self.diags.push(Diagnostic::new(
                codes::DOC_IMAGE,
                format!("image file `{path}` not found"),
            ));
        }
        Arc::make_mut(&mut self.image_cache).insert(key, r);
        r
    }
}

/// The size of an EPS file's `%%BoundingBox: llx lly urx ury` (bp; graphicx's default,
/// not `%%HiResBoundingBox`); a box `(atend)` is looked for again later in the file.
fn eps_bounding_box(data: &[u8]) -> Option<(Scaled, Scaled)> {
    let text = String::from_utf8_lossy(data);
    text.lines().find_map(|l| {
        let v: Vec<f64> = l
            .trim_end()
            .strip_prefix("%%BoundingBox:")?
            .split_whitespace()
            .map(str::parse)
            .collect::<Result<_, _>>()
            .ok()?;
        let [x0, y0, x1, y1] = v[..] else {
            return None;
        };
        let bp = |x: f64| Scaled((x * 65_781.76).round() as i32);
        Some((bp(x1 - x0), bp(y1 - y0)))
    })
}

/// The index of the last item of a vertical list that is not an anchor (`Dest`): folio
/// records anchors where LaTeX (without hyperref) puts nothing, so `\addvspace` and
/// `\addpenalty` look through them to the `\lastskip`.
fn last_non_anchor(items: &[VItem]) -> Option<usize> {
    items.iter().rposition(
        |it| !matches!(it, VItem::N(LNode::Whatsit(w)) if matches!(**w, Whatsit::Dest { .. })),
    )
}

/// The family of `\normalfont` and of the document's start: `\familydefault`
/// (`\sfdefault`, `\ttdefault`, or a family name equal to one of them), else roman
/// (SPEC §5.3).
fn default_family(names: &BTreeMap<String, String>) -> Family {
    let clean = |v: &str| {
        v.trim()
            .trim_matches(|c| c == '{' || c == '}')
            .trim()
            .to_string()
    };
    let Some(v) = names.get("familydefault").map(|v| clean(v)) else {
        return Family::Roman;
    };
    let v = v.trim_start_matches('\\');
    let named = |key: &str| names.get(key).is_some_and(|d| clean(d) == v);
    if v == "sfdefault" || named("sfdefault") {
        Family::Sans
    } else if v == "ttdefault" || named("ttdefault") {
        Family::Mono
    } else {
        Family::Roman
    }
}

#[cfg(test)]
mod family_tests {
    use super::{default_family, Family};
    use std::collections::BTreeMap;

    // SPEC §5.3: \familydefault picks the family of the document's start and \normalfont.
    #[test]
    fn s5_3_familydefault() {
        let mut n = BTreeMap::new();
        assert_eq!(default_family(&n), Family::Roman);
        n.insert("familydefault".to_string(), "\\sfdefault".to_string());
        assert_eq!(default_family(&n), Family::Sans);
        n.insert("familydefault".to_string(), "{\\ttdefault}".to_string());
        assert_eq!(default_family(&n), Family::Mono);
        n.insert("sfdefault".to_string(), "phv".to_string());
        n.insert("familydefault".to_string(), "phv".to_string());
        assert_eq!(default_family(&n), Family::Sans);
        n.insert("familydefault".to_string(), "ptm".to_string());
        assert_eq!(default_family(&n), Family::Roman);
    }

    // SPEC §5.3: a text font command has `\check@icl` inside and `\check@icr` after it.
    #[test]
    fn s5_3_text_font_commands_check_italic_corrections() {
        let t = crate::testing::compile_body("", "g \\textbf{x} \\textit{,y} \\textbf{}").tree();
        let bold = t.find("Font(Series(Bold))").expect("a bold group");
        assert!(
            t[bold..]
                .trim_start_matches("Font(Series(Bold))")
                .trim_start()
                .starts_with("MaybeIc"),
            "{t}"
        );
        assert_eq!(t.matches("MaybeIc").count(), 3, "{t}");
    }
}
