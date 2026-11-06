//! TikZ, a native subset (SPEC §5.11, §9.1 phase 3): the module declaration (`MODULE`:
//! `tikzpicture`, `\tikzset`, `\pgfmathsetmacro`, ..) and the picture model the builder
//! hands the typesetter (`Picture`, `Stmt`, `El`, `PNode`, `Coord`, the typed keys `Opt`).
//!
//! - `build.rs`: the builder side. It reads the statements of a picture from the AST
//!   (the body is TikZ code, parsed as text, `@foreign`), applies `\tikzset` styles,
//!   unrolls `\foreach`, evaluates beamer overlays, types the keys ([`Opt`]) and turns
//!   node texts into document-tree nodes. The result is a [`Picture`] (`Node::Picture`).
//! - `typeset.rs`: the layout hook. It typesets the node texts, evaluates coordinates
//!   (pgfmath, `math.rs`), node shapes and anchors, paths, arrow tips and the bounding
//!   box, and lowers the picture to an hbox of `Whatsit::Fill`/`Whatsit::Stroke` paths
//!   and placed text boxes (ADR-0006, ADR-0015).

mod build;
pub(crate) mod math;

pub(crate) use build::{direction, TikzState};

use super::{Call, EnvCall, Module};
use crate::build::Builder;
use crate::tree::Node;
use folio_layout::Color;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["tikz"],
    load: Some(load),
    commands: &[(
        &[
            "tikzset",
            "tikzstyle",
            "usetikzlibrary",
            "usepgflibrary",
            "pgfkeys",
            "pgfmathsetmacro",
            "pgfmathtruncatemacro",
            "pgfmathsetlengthmacro",
            "pgfdeclarelayer",
            "pgfsetlayers",
            "tikzsetnextfilename",
            "tikzexternalize",
        ],
        command,
    )],
    environments: &[(&["tikzpicture"], environment)],
    ..Module::EMPTY
};

/// tikz loads xcolor: its base colours are known.
fn load(b: &mut Builder<'_>, _: &super::Load<'_>) {
    if !b.settings.colors.loaded {
        b.settings.colors.load_options(&[]);
    }
}

fn command(b: &mut Builder<'_>, c: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    b.tikz_command(c);
    true
}

fn environment(b: &mut Builder<'_>, e: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    b.tikz_picture(e.env, out);
    true
}

/// A picture: its options and statements (SPEC §5.11).
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    /// The picture's own options.
    pub opts: Vec<Opt>,
    /// The statements, in order.
    pub body: Vec<Stmt>,
}

/// One statement.
#[derive(Clone, Debug, PartialEq)]
pub enum Stmt {
    /// A `scope` (or a `{..}` group of statements): its options apply inside.
    Scope(Vec<Opt>, Vec<Stmt>),
    /// A path command (`\draw`, `\fill`, `\path`, `\node`, `\coordinate`, ...).
    Path(Box<Path>),
}

/// A path command.
#[derive(Clone, Debug, PartialEq)]
pub struct Path {
    /// Its options (`\draw` is `draw`, `\fill` is `fill`, ...).
    pub opts: Vec<Opt>,
    /// The path elements.
    pub items: Vec<El>,
    /// Covered by a beamer overlay (`\uncover`, `\pause`): it takes its room but is
    /// not painted.
    pub hidden: bool,
}

/// A path element.
#[derive(Clone, Debug, PartialEq)]
pub enum El {
    /// A coordinate that starts a subpath.
    Move(Coord),
    /// `-- c`
    Line(Coord),
    /// `|- c` (vertical first)
    Vh(Coord),
    /// `-| c` (horizontal first)
    Hv(Coord),
    /// `.. controls a [and b] .. c`
    Curve(Coord, Option<Coord>, Coord),
    /// `to[opts] c` and `edge[opts] c` (an edge is a separate path), with the nodes
    /// written between the operation and its target.
    To {
        /// `edge` rather than `to`.
        edge: bool,
        /// The operation's options (`bend left`, `out`, `in`, `loop`, arrows ...).
        opts: Vec<Opt>,
        /// The target.
        target: Coord,
        /// Nodes on the connection.
        nodes: Vec<PNode>,
    },
    /// `rectangle c`
    Rect(Coord),
    /// `circle [opts] [(r)]`
    Circle(Vec<Opt>, Option<String>),
    /// `ellipse [opts] [(rx and ry)]`
    Ellipse(Vec<Opt>, Option<(String, String)>),
    /// `arc [opts] [(start:end:radius)]`
    Arc(Vec<Opt>, Option<[String; 3]>),
    /// `grid [opts] c`
    Grid(Vec<Opt>, Coord),
    /// `cycle`
    Cycle,
    /// A node on the path: at the current point, along the last segment (`pos`), or,
    /// when written between an operation and its coordinate (`-- node {..} (b)`,
    /// `true`), along that segment.
    Node(Box<PNode>, bool),
    /// `coordinate (name)` on a path (a named point).
    Coordinate(String),
}

/// A node.
#[derive(Clone, Debug, PartialEq)]
pub struct PNode {
    /// Its options (styles applied).
    pub opts: Vec<Opt>,
    /// `(name)`
    pub name: Option<String>,
    /// `at (c)`
    pub at: Option<Coord>,
    /// The text, as document-tree nodes.
    pub body: Vec<Node>,
    /// The other parts of a `rectangle split` (`\nodepart{two}` ..).
    pub parts: Vec<Vec<Node>>,
    /// A `\coordinate`: a point, no box.
    pub point: bool,
}

/// How a coordinate is relative to the previous point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rel {
    /// Absolute.
    Abs,
    /// `+(..)`: relative, the current point stays.
    Plus,
    /// `++(..)`: relative, it becomes the current point.
    PlusPlus,
}

/// A coordinate.
#[derive(Clone, Debug, PartialEq)]
pub struct Coord {
    /// Relative or absolute.
    pub rel: Rel,
    /// What it names.
    pub kind: CoordKind,
}

/// The kinds of coordinates.
#[derive(Clone, Debug, PartialEq)]
pub enum CoordKind {
    /// `(x,y)`: numbers in the `x`/`y` units, or dimensions.
    Xy(String, String),
    /// `(angle:radius)`
    Polar(String, String),
    /// `(name)` or `(name.anchor)`
    Node(String, Option<String>),
    /// `(a |- b)` (`true`: x of `a`, y of `b`) and `(a -| b)`.
    Perp(Box<Coord>, Box<Coord>, bool),
    /// calc: `($ ... $)`, a sum of scaled terms.
    Calc(Vec<CalcTerm>),
    /// `([xshift=2pt]c)`: a coordinate under its own options.
    Opts(Vec<Opt>, Box<Coord>),
}

/// One term of a calc expression: `± [factor*] base [!t!target ...]`.
#[derive(Clone, Debug, PartialEq)]
pub struct CalcTerm {
    /// `-` before the term.
    pub neg: bool,
    /// `factor*`
    pub factor: Option<String>,
    /// The base coordinate.
    pub base: Coord,
    /// `!t!(b)` partway modifiers (`t` a number, or a dimension: a distance).
    pub partway: Vec<(String, Coord)>,
}

/// An arrow tip's shape (SPEC §5.11: the common tips, drawn as pgf's shapes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TipKind {
    /// No tip.
    None,
    /// `>` / `to`: the classic open tip.
    To,
    /// `latex` / `Latex`: a filled tip with curved sides.
    Latex,
    /// `stealth` / `Stealth`: a filled tip with a notch.
    Stealth,
    /// `|`: a bar.
    Bar,
    /// `*`: a filled disc.
    Disc,
    /// `o`: an open circle.
    Circle,
    /// The default tip (`>`), set by `>=`.
    Default,
}

/// An arrow tip: its shape, whether it is an `arrows.meta` tip (those count in the
/// bounding box, pgf's classic tips do not) and its `length`/`width` in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tip {
    /// The shape.
    pub kind: TipKind,
    /// An `arrows.meta` tip (`Stealth`, `Latex[length=3mm]`).
    pub meta: bool,
    /// `length=`
    pub length: Option<f64>,
    /// `width=`
    pub width: Option<f64>,
}

impl Tip {
    /// No tip.
    pub const NONE: Tip = Tip::new(TipKind::None);

    /// A classic tip of this shape.
    pub const fn new(kind: TipKind) -> Tip {
        Tip {
            kind,
            meta: false,
            length: None,
            width: None,
        }
    }
}

/// Where a node is placed relative to its position (`above`, `below left=of a`).
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    /// The direction: `(dx, dy)` with each in `-1..=1`.
    pub dir: (i8, i8),
    /// `=of name` (the positioning library) or the old `right of=name`.
    pub of: Option<String>,
    /// `of`-style (positioning: border to border) rather than `right of` (centre to
    /// centre).
    pub border: bool,
    /// The distance (`above=2mm`, `below=1cm of a`, `below=1 and 2 of a`).
    pub dist: Option<String>,
}

/// A node shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// `rectangle` (the default).
    Rect,
    /// `circle`
    Circle,
    /// `ellipse`
    Ellipse,
    /// `coordinate`: a point.
    Point,
    /// `diamond`
    Diamond,
    /// `rectangle split`: parts stacked vertically (`\nodepart`).
    Split,
}

/// A typed key (SPEC §5.11). Values that depend on the typesetter (lengths, units)
/// are pgfmath expressions, evaluated at layout.
#[derive(Clone, Debug, PartialEq)]
pub enum Opt {
    /// `draw` / `draw=c` / `draw=none` (`Some(None)`: in the current colour).
    #[allow(clippy::option_option)]
    Draw(Option<Option<Color>>),
    /// `fill` / `fill=c` / `fill=none` (`Some(None)`: in the current colour).
    #[allow(clippy::option_option)]
    Fill(Option<Option<Color>>),
    /// A colour (`red`, `color=red`): stroke, fill and text.
    Color(Color),
    /// `text=c`
    Text(Color),
    /// `line width=..`, `thin`, `thick`, ... (an expression).
    LineWidth(String),
    /// A dash pattern (on/off expressions); empty: solid.
    Dash(Vec<String>),
    /// `opacity`, `fill opacity`, `draw opacity` (0..1): which ones (`d`, `f`, `t`).
    Opacity(f64, &'static str),
    /// `->`, `<->`, `-latex`, `arrows=..`: start and end tips.
    Arrows(Tip, Tip),
    /// `>=tip`
    DefaultTip(Tip),
    /// `rounded corners[=r]`; `None` for `sharp corners`.
    Rounded(Option<String>),
    /// `line cap`, `line join`.
    Cap(folio_layout::LineCap),
    /// `line join`
    Join(folio_layout::LineJoin),
    /// `scale`, `xscale`, `yscale` (`x`, `y`, `b`oth).
    Scale(String, char),
    /// `xshift`, `yshift` (a dimension or a number in points).
    Shift(String, char),
    /// `shift={(c)}`
    ShiftTo(Coord),
    /// `rotate=deg`
    Rotate(String),
    /// `x=`, `y=`: the unit vectors (a length, or a coordinate).
    Unit(char, UnitVec),
    /// `shorten <`/`shorten >`
    Shorten(char, String),
    /// A node shape.
    Shape(Shape),
    /// `anchor=..`
    Anchor(String),
    /// `above`, `below left=of a`, `right of=a`, ...
    Place(Place),
    /// `inner sep` (`b`oth, `x`, `y`)
    InnerSep(String, char),
    /// `outer sep`
    OuterSep(String),
    /// `minimum width`, `minimum height`, `minimum size` (`w`, `h`, `b`)
    MinSize(String, char),
    /// `text width=..`
    TextWidth(String),
    /// `align=left|center|right` (`l`, `c`, `r`)
    Align(char),
    /// `font=..`: declarations put before the node text.
    Font(Vec<Node>),
    /// `fit={(a) (b)}`: the node covers these points and nodes.
    Fit(Vec<Coord>),
    /// `name=..`
    Name(String),
    /// `on background layer`, `pgfonlayer{background}`: painted behind.
    Background,
    /// beamer: `visible on=<..>` off this slide: room taken, nothing painted.
    Hidden,
    /// `rectangle split part fill={c1,c2,..}` (`None`: not filled).
    PartFill(Vec<Option<Color>>),
    /// `node distance=a [and b]`
    NodeDistance(String, Option<String>),
    /// `pos=t`, `midway`, `near start`, ...
    Pos(f64),
    /// `sloped` (nodes on paths rotate with them): accepted, not rotated.
    Sloped,
    /// `label=[opts]pos:text` / `pin=`: another node next to this one; a pin has
    /// the options of its edge.
    Label(Box<PNode>, String, Option<Vec<Opt>>),
    /// `bend left[=a]` / `bend right[=a]` (positive: left).
    Bend(f64),
    /// `out=`, `in=`
    OutIn(char, f64),
    /// `looseness=`
    Looseness(f64),
    /// `loop`, `loop left`, ... (the direction in degrees)
    Loop(f64),
    /// `radius`, `x radius`, `y radius` (`b`, `x`, `y`)
    Radius(String, char),
    /// `start angle`, `end angle`, `delta angle` (`s`, `e`, `d`)
    Angle(String, char),
    /// `step=..` (grid; `b`, `x`, `y`)
    Step(String, char),
    /// `baseline[=dim or (c)]`
    Baseline(Option<Coord>),
    /// `overlay`: the picture takes no room.
    Overlay,
    /// `inner xsep` ... font is part of the node body; `use as bounding box`.
    BoundingBox,
    /// The `\clip` path: clipping is not done, but the bounding box is.
    Clip,
    /// `aspect=` (diamonds)
    Aspect(f64),
    /// `double`: drawn as one line.
    Double,
    /// `shape border rotate`, `rotate` on nodes: ignored geometry, kept for intent.
    Ignored,
}

/// A unit vector of `x=`/`y=`.
#[derive(Clone, Debug, PartialEq)]
pub enum UnitVec {
    /// `x=2cm`: along the axis.
    Len(String),
    /// `x={(1,0.5)}`: a vector.
    Vec(Coord),
}
