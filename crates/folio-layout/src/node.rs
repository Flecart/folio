//! The layout IR: boxes, glue, kerns, penalties and friends (SPEC §6.1).
//!
//! Lists are plain `Vec<Node>`; a box owns its list. A box is held in an `Arc` and
//! changed copy-on-write (`Arc::make_mut`), so cloning a list copies no box: the §7
//! fixpoint's history and the pages share one main vertical list (ADR-0019). There
//! are no cyclic references and boxes have value semantics, so trees can be moved,
//! sliced and compared freely. Code that walks a list mutably makes a box unique only
//! where it changes it.
//!
//! # IR contract
//!
//! Who creates (C) and who consumes (U) each variant. Every consumer matches
//! [`Node`] and [`Whatsit`] exhaustively (no `_` arms), so a new variant fails
//! to compile wherever it must be handled.
//!
//! | Variant | Created by | Consumed by |
//! |---|---|---|
//! | `Glyph`, `Ligature`, `Kern`, `Glue`, `Disc`, `Math`, `Penalty` | text builder, math layout | packing, line and page breaking, PDF text |
//! | `HList`, `VList`, `Rule` | everywhere | packing, PDF output |
//! | `Mark`, `Insert` | document layer | page builder (removed from the page body) |
//! | `Image` | document layer (`\includegraphics`, an [`ImageId`] from `folio-pdf`'s image store) | PDF output |
//! | `Whatsit::Language` | document layer | hyphenation; ignored by output |
//! | `Whatsit::LinkStart`/`LinkEnd` | document layer (hyperref, `\url`) | PDF link annotations |
//! | `Whatsit::Dest` | document layer (labels, citations, headings: the anchor name) | page-reference resolution, PDF destinations |
//! | `Whatsit::Marker` | document layer (an opaque [`MarkerId`] into its own table: page style, numbering, float and wrap instructions, leaders) | the creating document layer only (page builder, post-passes); ignored by layout and output |
//! | `Whatsit::Save`/`SetMatrix`/`Restore` | document layer (graphicx, adjustbox) | PDF `q`/`cm`/`Q` |
//! | `Whatsit::Color` | document layer (xcolor, colortbl, hyperref `colorlinks`) | PDF colour stack (SPEC §6.6) |
//! | `Whatsit::Fill` | document layer (tcolorbox's frame and backgrounds, `TikZ` fills) | PDF `q`, fill colour, path, `f`/`f*`, `Q` |
//! | `Whatsit::Stroke` | document layer (`TikZ` lines, ADR-0015) | PDF `q`, stroke colour, line state, path, `S`, `Q` |
//! | `Whatsit::Source` | document layer (`--synctex`: before words, a byte of the parsed source) | `SyncTeX` records of the PDF writer (SPEC §9.4); ignored by layout and the content stream |
//!
//! Pairing invariants (the document layer guarantees them; the PDF writer
//! tolerates violations without panicking):
//! - `Save` … `Restore` are balanced within one box, with `SetMatrix` only
//!   between them; the writer emits `q`/`Q` so the content stream stays balanced.
//! - `LinkStart` … `LinkEnd` pair up in document order and do not nest.
//! - Every `ColorOp::Push` has a matching `ColorOp::Pop` later in document
//!   order, possibly on a later line or page (the stack persists); an
//!   unmatched `Pop` is ignored.
//! - Layout treats all whatsits as zero-size, non-discardable items that are
//!   not breakpoints, and keeps them at line and page breaks.

use crate::font::FontId;
use crate::glue::{Glue, GlueSet};
use crate::scaled::Scaled;
use std::sync::Arc;

/// A horizontal or vertical list.
pub type NodeList = Vec<Node>;

/// One item of a horizontal or vertical list.
#[derive(Clone, Debug, PartialEq, Hash)]
pub enum Node {
    /// A character of a font (TeX's char node).
    Glyph(Glyph),
    /// A ligature: one glyph that stands for several input characters.
    Ligature(Box<Ligature>),
    /// A box whose list is horizontal.
    HList(Arc<BoxNode>),
    /// A box whose list is vertical.
    VList(Arc<BoxNode>),
    /// A rule (filled rectangle).
    Rule(Rule),
    /// Glue.
    Glue(GlueNode),
    /// A kern (rigid space).
    Kern(Kern),
    /// A penalty: the cost of breaking here.
    Penalty(i32),
    /// A discretionary break.
    Disc(Box<Disc>),
    /// The boundary of inline math (`$`). Its width is `\mathsurround`.
    Math(MathNode),
    /// A mark (running heads, SPEC §6.3 item 4).
    Mark(Box<Mark>),
    /// Insertion material (footnotes; floats hook here, SPEC §6.3).
    Insert(Box<Insert>),
    /// An external image placed like a rule (SPEC §8).
    Image(Box<ImageNode>),
    /// Non-typesetting information for later stages.
    Whatsit(Box<Whatsit>),
}

/// A character of a font, with its metrics copied in so that packing never
/// needs the font tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Glyph {
    /// The font.
    pub font: FontId,
    /// The character code in the font's encoding.
    pub ch: u16,
    /// Character width.
    pub width: Scaled,
    /// Character height.
    pub height: Scaled,
    /// Character depth.
    pub depth: Scaled,
}

/// A ligature node: the glyph `glyph` replaces the characters `orig`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Ligature {
    /// The ligature character.
    pub glyph: Glyph,
    /// The original characters (used by hyphenation and text extraction).
    pub orig: Vec<u16>,
    /// The ligature involved the left boundary character.
    pub left_boundary: bool,
    /// The ligature involved the right boundary character.
    pub right_boundary: bool,
}

/// A box: an hlist or vlist with its dimensions and glue setting.
#[derive(Clone, Debug, PartialEq, Default, Hash)]
pub struct BoxNode {
    /// Width.
    pub width: Scaled,
    /// Height above the baseline.
    pub height: Scaled,
    /// Depth below the baseline.
    pub depth: Scaled,
    /// Shift: down for boxes in hlists, right for boxes in vlists.
    pub shift: Scaled,
    /// How the glue in `list` is set.
    pub glue_set: GlueSet,
    /// Contents.
    pub list: NodeList,
}

/// A rule. `None` dimensions are "running": they extend to the enclosing box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub struct Rule {
    /// Width (running in vlists by default).
    pub width: Option<Scaled>,
    /// Height (running in hlists by default).
    pub height: Option<Scaled>,
    /// Depth (running in hlists by default).
    pub depth: Option<Scaled>,
}

/// Where a glue item came from. Only used for display and for the
/// "is this the `\rightskip`" checks of the line breaker.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub enum GlueKind {
    /// Ordinary glue (`\hskip`, `\vskip`, interword space, ...).
    #[default]
    Normal,
    /// `\baselineskip` glue.
    BaselineSkip,
    /// `\lineskip` glue.
    LineSkip,
    /// `\parskip` glue.
    ParSkip,
    /// `\leftskip` glue.
    LeftSkip,
    /// `\rightskip` glue.
    RightSkip,
    /// `\topskip` glue.
    TopSkip,
    /// `\parfillskip` glue.
    ParFillSkip,
    /// `\spaceskip`/`\xspaceskip` or font interword glue.
    Space,
    /// `\splittopskip` glue.
    SplitTopSkip,
    /// `\thinmuskip` between math atoms.
    ThinMuSkip,
    /// `\medmuskip` between math atoms.
    MedMuSkip,
    /// `\thickmuskip` between math atoms.
    ThickMuSkip,
    /// `\abovedisplayskip`.
    AboveDisplaySkip,
    /// `\belowdisplayskip`.
    BelowDisplaySkip,
    /// `\abovedisplayshortskip`.
    AboveDisplayShortSkip,
    /// `\belowdisplayshortskip`.
    BelowDisplayShortSkip,
}

/// A glue item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GlueNode {
    /// The specification.
    pub spec: Glue,
    /// Provenance (display only).
    pub kind: GlueKind,
}

/// The kind of a kern; only explicit kerns disappear at line breaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub enum KernKind {
    /// A kern from the font's kerning program (TeX subtype `normal`).
    #[default]
    Font,
    /// `\kern` or italic correction (TeX subtype `explicit`).
    Explicit,
    /// Accent positioning kern.
    Accent,
}

/// A kern item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Kern {
    /// The kern width (or height in vlists).
    pub width: Scaled,
    /// Kind.
    pub kind: KernKind,
}

/// A discretionary break: `pre` ends the line, `post` starts the next one,
/// `replace` is typeset when there is no break.
///
/// Unlike TeX, which keeps the replacement text in the main list after the
/// disc node, Folio stores it inside the node. The two forms are equivalent.
#[derive(Clone, Debug, PartialEq, Default, Hash)]
pub struct Disc {
    /// Material at the end of the line if broken here.
    pub pre: NodeList,
    /// Material at the start of the next line if broken here.
    pub post: NodeList,
    /// Material typeset if not broken here.
    pub replace: NodeList,
}

/// Inline math boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MathNode {
    /// `\mathsurround` width.
    pub width: Scaled,
    /// `true` for the end of the formula.
    pub after: bool,
}

/// A mark: text for running heads.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Mark {
    /// Mark class (0 for `\mark`).
    pub class: u16,
    /// The mark text.
    pub text: String,
}

/// An insertion (TeX's `\insert n`).
#[derive(Clone, Debug, PartialEq, Hash)]
pub struct Insert {
    /// Insertion class (e.g. the footnote class).
    pub class: u8,
    /// The vertical list to insert.
    pub list: NodeList,
    /// Natural height plus depth of `list`.
    pub height: Scaled,
    /// `\splitmaxdepth` for splitting.
    pub depth: Scaled,
    /// `\splittopskip` for splitting.
    pub split_top_skip: Glue,
    /// `\floatingpenalty`.
    pub float_cost: i32,
}

/// An external image, sized like a rule.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ImageNode {
    /// The image in the document's image table (see `folio-pdf`).
    pub image: ImageId,
    /// Width.
    pub width: Scaled,
    /// Height.
    pub height: Scaled,
    /// Depth.
    pub depth: Scaled,
}

/// An image in the document's image table (`folio_pdf::ImageStore`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ImageId(pub usize);

impl std::fmt::Display for ImageId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// An opaque marker id: an index into the marker table of the stage that created the
/// [`Whatsit::Marker`] (ADR-0006: the IR stays free of package-specific variants).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MarkerId(pub u32);

/// Where a link goes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum LinkTarget {
    /// An external URI (`\url`, `\href`).
    Uri(String),
    /// A destination in the document: the name of an anchor ([`Whatsit::Dest`]),
    /// e.g. `L:key` for a label or `cite.key` for a citation.
    Dest(String),
}

/// Non-typesetting items.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Whatsit {
    /// Change of hyphenation language within a paragraph (`\setlanguage`).
    Language {
        /// Language number.
        lang: u8,
        /// `\lefthyphenmin`.
        left_min: u8,
        /// `\righthyphenmin`.
        right_min: u8,
    },
    /// Start of a hyperlink (SPEC §8).
    LinkStart {
        /// Where the link goes.
        target: LinkTarget,
    },
    /// End of a hyperlink.
    LinkEnd,
    /// A named destination: an anchor for page references and PDF links.
    Dest {
        /// Destination name.
        name: String,
    },
    /// An instruction of the stage that created it to itself, such as a page-builder
    /// instruction of the document layer. The id indexes that stage's own table;
    /// layout and the PDF writer pass it through unchanged.
    Marker(MarkerId),
    /// pdfTeX's `\pdfsave`: saves the graphics state (PDF `q`) (SPEC §6.1, §8).
    Save,
    /// pdfTeX's `\pdfsetmatrix{a b c d}` at the current point: the following material
    /// is transformed by the matrix about the current position (SPEC §6.1, §8).
    /// Entries are 16.16 fixed point (65536 = 1.0). Layout ignores it: boxes keep the
    /// dimensions the document layer computed for the transformed result.
    SetMatrix {
        /// `a`
        a: i32,
        /// `b`
        b: i32,
        /// `c`
        c: i32,
        /// `d`
        d: i32,
    },
    /// pdfTeX's `\pdfrestore` (PDF `Q`).
    Restore,
    /// A `SyncTeX` point (SPEC §9.4): the material that follows comes from this byte of
    /// the parsed source. Zero-width and ignored by layout; the PDF writer records its
    /// position and that of the enclosing line, and writes nothing for it.
    Source(u32),
    /// An operation on the colour stack (SPEC §6.6), like pdfTeX's
    /// `\pdfcolorstack 0 push/pop/set`.
    Color(ColorOp),
    /// A filled vector path at the current point (SPEC §6.1, §8), in its own colour:
    /// what pgf's `\pgfusepath{fill}` writes through `\pdfliteral`. Layout ignores it
    /// (zero size); the document layer reserves the room for it.
    Fill(Box<FillPath>),
    /// A stroked vector path at the current point (SPEC §6.1, §8, ADR-0015), in its own
    /// colour, line width, caps, joins and dash pattern: what pgf's
    /// `\pgfusepath{stroke}` writes. Layout ignores it (zero size); the document layer
    /// reserves the room for it.
    Stroke(Box<StrokePath>),
}

/// A stroked path (`Whatsit::Stroke`): PDF's path operators and `S`, with the line
/// state set between `q` and `Q`. Coordinates are relative to the current point, x to
/// the right and y upwards, as in [`FillPath`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct StrokePath {
    /// The stroke colour; the colour stack is not changed.
    pub color: Color,
    /// The line width (PDF `w`).
    pub width: Scaled,
    /// The line cap (PDF `J`).
    pub cap: LineCap,
    /// The line join (PDF `j`).
    pub join: LineJoin,
    /// The dash pattern: alternating on and off lengths (PDF `d`); empty is solid.
    pub dash: Vec<Scaled>,
    /// The dash phase.
    pub dash_phase: Scaled,
    /// The subpaths.
    pub segments: Vec<PathSeg>,
}

/// The shape at the open ends of a stroked path (PDF `J`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LineCap {
    /// The stroke ends at the end point (`0 J`, pgf's default).
    #[default]
    Butt,
    /// A half disc (`1 J`).
    Round,
    /// A half square (`2 J`).
    Square,
}

/// The shape at the corners of a stroked path (PDF `j`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LineJoin {
    /// Mitred corners, miter limit 10 (`0 j`, pgf's default).
    #[default]
    Miter,
    /// Rounded corners (`1 j`).
    Round,
    /// Bevelled corners (`2 j`).
    Bevel,
}

/// A filled path (`Whatsit::Fill`): PDF's `m`, `l`, `c`, `h` and `f`/`f*` operators.
/// Coordinates are relative to the current point, x to the right and y upwards.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FillPath {
    /// The fill colour; the colour stack is not changed.
    pub color: Color,
    /// The even-odd rule (`f*`) instead of nonzero winding (`f`).
    pub even_odd: bool,
    /// The subpaths.
    pub segments: Vec<PathSeg>,
}

/// One segment of a [`FillPath`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PathSeg {
    /// `x y m`: start a subpath.
    MoveTo(Scaled, Scaled),
    /// `x y l`: a straight line.
    LineTo(Scaled, Scaled),
    /// `x1 y1 x2 y2 x3 y3 c`: a cubic Bézier curve with two control points.
    CurveTo([(Scaled, Scaled); 3]),
    /// `h`: close the subpath.
    Close,
}

/// A colour in a PDF device colour space (SPEC §6.6). Components are
/// 16.16 fixed point in `0..=65536` (65536 = 1.0), the precision of
/// xcolor's arithmetic.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Color {
    /// `/DeviceGray` (`g`/`G`): 0 is black.
    Gray(u32),
    /// `/DeviceRGB` (`rg`/`RG`).
    Rgb(u32, u32, u32),
    /// `/DeviceCMYK` (`k`/`K`).
    Cmyk(u32, u32, u32, u32),
}

impl Color {
    /// Black (`0 g 0 G`), the colour at the bottom of the stack.
    pub const BLACK: Color = Color::Gray(0);
}

/// A colour stack operation (SPEC §6.6). The colour applies to both fill
/// and stroke (text, rules, images masks); it lasts until the matching
/// `Pop`, across line and page breaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ColorOp {
    /// Push a colour (xcolor's `\set@color`).
    Push(Color),
    /// Pop back to the previous colour (`\reset@color`).
    Pop,
    /// Replace the colour on top of the stack.
    Set(Color),
}

impl Node {
    /// Glue node helper.
    pub fn glue(spec: Glue) -> Node {
        Node::Glue(GlueNode {
            spec,
            kind: GlueKind::Normal,
        })
    }

    /// Glue node with provenance.
    pub fn glue_kind(spec: Glue, kind: GlueKind) -> Node {
        Node::Glue(GlueNode { spec, kind })
    }

    /// Explicit kern helper.
    pub fn kern(width: Scaled) -> Node {
        Node::Kern(Kern {
            width,
            kind: KernKind::Explicit,
        })
    }

    /// An empty hbox of the given width (e.g. the paragraph indent).
    pub fn empty_hbox(width: Scaled) -> Node {
        Node::HList(Arc::new(BoxNode {
            width,
            ..BoxNode::default()
        }))
    }

    /// Is this a char or ligature node?
    pub fn is_char(&self) -> bool {
        matches!(self, Node::Glyph(_) | Node::Ligature(_))
    }

    /// TeX's `precedes_break`/`non_discardable`: boxes, rules, inserts,
    /// marks, ligatures, discretionaries and whatsits (type < `math_node`).
    pub fn is_non_discardable(&self) -> bool {
        !matches!(
            self,
            Node::Glue(_) | Node::Kern(_) | Node::Penalty(_) | Node::Math(_)
        )
    }

    /// Natural width as seen in a horizontal list. For a discretionary this
    /// is the width of its replacement text.
    pub fn width(&self) -> Scaled {
        match self {
            Node::Glyph(g) => g.width,
            Node::Ligature(l) => l.glyph.width,
            Node::HList(b) | Node::VList(b) => b.width,
            Node::Rule(r) => r.width.unwrap_or(Scaled::ZERO),
            Node::Glue(g) => g.spec.width,
            Node::Kern(k) => k.width,
            Node::Math(m) => m.width,
            Node::Disc(d) => d.replace.iter().map(Node::width).sum(),
            Node::Image(i) => i.width,
            Node::Penalty(_) | Node::Mark(_) | Node::Insert(_) | Node::Whatsit(_) => Scaled::ZERO,
        }
    }
}

impl BoxNode {
    /// Wraps the box as an hlist node.
    pub fn into_hlist(self) -> Node {
        Node::HList(Arc::new(self))
    }

    /// Wraps the box as a vlist node.
    pub fn into_vlist(self) -> Node {
        Node::VList(Arc::new(self))
    }
}
