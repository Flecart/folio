//! The typed document tree (SPEC §5).
//!
//! The builder ([`crate::build()`]) turns the expanded AST into a [`Document`]: a
//! sequence of [`Node`]s that are either *block* nodes (§5.1: headings, lists, floats,
//! tables, display math, ...) or *inline* nodes (§5.2: text, spaces, font changes, math,
//! refs, footnotes, ...). Font and paragraph declarations (`\bfseries`, `\centering`)
//! are explicit [`Node::Font`]/[`Node::Par`] nodes that last until the end of the
//! enclosing [`Node::Group`] or block, exactly as in LaTeX (§5.3).
//!
//! Counters are already resolved here (§5.4): every numbered object carries its
//! formatted number. Labels (§5.5) are collected in [`Document::labels`]; refs keep the
//! key and are looked up at layout time, so forward references work in one pass. Page
//! numbers are the only values that depend on layout; they are resolved by the
//! fixpoint of §7 ([`crate::resolve`]).

use folio_syntax::NodeId;
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// NFSS font family axis (§5.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Family {
    /// `\rmfamily`
    Roman,
    /// `\sffamily`
    Sans,
    /// `\ttfamily`
    Mono,
}

/// NFSS series axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Series {
    /// `\mdseries`
    Medium,
    /// `\bfseries`
    Bold,
}

/// NFSS shape axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Shape {
    /// `\upshape`
    Upright,
    /// `\itshape`
    Italic,
    /// `\slshape`
    Slanted,
    /// `\scshape`
    SmallCaps,
}

/// The size commands `\tiny` .. `\Huge` (index into the class size table).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum Size {
    /// `\tiny`
    Tiny,
    /// `\scriptsize`
    Script,
    /// `\footnotesize`
    Footnote,
    /// `\small`
    Small,
    /// `\normalsize`
    #[default]
    Normal,
    /// `\large`
    Large1,
    /// `\Large`
    Large2,
    /// `\LARGE`
    Large3,
    /// `\huge`
    Huge1,
    /// `\Huge`
    Huge2,
}

impl Size {
    /// All sizes, smallest first.
    pub const ALL: [Size; 10] = [
        Size::Tiny,
        Size::Script,
        Size::Footnote,
        Size::Small,
        Size::Normal,
        Size::Large1,
        Size::Large2,
        Size::Large3,
        Size::Huge1,
        Size::Huge2,
    ];

    /// The size for a command name (`small`, `Large`, ...).
    pub fn from_command(name: &str) -> Option<Size> {
        Some(match name {
            "tiny" => Size::Tiny,
            "scriptsize" => Size::Script,
            "footnotesize" => Size::Footnote,
            "small" => Size::Small,
            "normalsize" => Size::Normal,
            "large" => Size::Large1,
            "Large" => Size::Large2,
            "LARGE" => Size::Large3,
            "huge" => Size::Huge1,
            "Huge" => Size::Huge2,
            _ => return None,
        })
    }

    /// Index in [`Size::ALL`].
    pub fn index(self) -> usize {
        self as usize
    }
}

/// A font declaration (§5.3). It lasts until the end of the enclosing group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FontDecl {
    /// Change the family.
    Family(Family),
    /// Change the series.
    Series(Series),
    /// Change the shape.
    Shape(Shape),
    /// Change the size (and `\baselineskip`).
    Size(Size),
    /// `\fontsize{size}{skip}\selectfont` (and LaTeX 2.09's `\@setsize`): an exact size
    /// and `\baselineskip`, in sp.
    Exact {
        /// The font size.
        size: i32,
        /// The `\baselineskip`.
        skip: i32,
    },
    /// `\normalfont`: roman, medium, upright (size unchanged).
    Normal,
    /// `\em`: toggles italic/upright.
    Emph,
}

/// A paragraph-level declaration.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ParDecl {
    /// `\centering`
    Centering,
    /// `\raggedright`
    RaggedRight,
    /// `\raggedleft`
    RaggedLeft,
    /// `\justifying` / the default.
    Justified,
}

/// Kinds of references (§5.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RefKind {
    /// `\ref`
    Ref,
    /// `\pageref`
    PageRef,
    /// varioref's `\vref`: keys `[label, anchor at the call]`
    VRef,
    /// varioref's `\vpageref`: keys `[label, anchor at the call]`, text the `same`
    /// argument when given
    VPageRef,
    /// `\eqref`: `(n)`
    EqRef,
    /// `\autoref`: name + number
    AutoRef,
    /// `\cref`
    Cref,
    /// `\Cref`
    CrefCap,
    /// `\cpageref`
    CPageRef,
    /// `\crefrange`
    CrefRange,
    /// `\namecref`
    NameCref,
    /// `\labelcref`
    LabelCref,
    /// `\nameref`: the title
    NameRef,
    /// `\subref` (subcaption): the sub-float's own label, `b` for figure 1b
    SubRef,
}

/// A logo typeset with its kerns and lowered letters (`\TeX`, `\LaTeX`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Logo {
    /// `\TeX`
    TeX,
    /// `\LaTeX` (and `\LaTeXe`)
    LaTeX,
}

impl Logo {
    /// The logo as plain text.
    pub fn plain(self) -> &'static str {
        match self {
            Logo::TeX => "TeX",
            Logo::LaTeX => "LaTeX",
        }
    }
}

/// A page-dependent value of a running head or foot, filled in when the page is
/// composed (`\thepage`, `\leftmark`, `\rightmark`, SPEC §6.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PageVar {
    /// `\thepage`
    Page,
    /// `\leftmark`
    LeftMark,
    /// `\rightmark`
    RightMark,
}

/// Horizontal glue or vertical space given as a length expression, evaluated at
/// layout time (it may use `em`, `\textwidth`, ...).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LengthExpr(pub String);

/// A heading (`\section` etc.): [`Node::Heading`], boxed to keep [`Node`] small.
#[derive(Clone, Debug, PartialEq)]
pub struct Heading {
    /// Level: -1 part, 0 chapter, 1 section, 2 subsection, 3 subsubsection,
    /// 4 paragraph, 5 subparagraph.
    pub level: i32,
    /// Formatted number, `None` if unnumbered.
    pub number: Option<String>,
    /// Title.
    pub title: Vec<Node>,
    /// Mark text for running heads.
    pub mark: String,
    /// Anchor for the TOC page.
    pub anchor: String,
    /// `\chapter` in an appendix: "Appendix" instead of "Chapter".
    pub appendix: bool,
    /// The starred form (`\@ssect`: no mark or contents entry after a run-in title,
    /// so `\@xsect`'s `\unskip` removes a space at its end).
    pub star: bool,
}

/// The kind of a list (§5.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ListKind {
    /// `itemize`
    Itemize,
    /// `enumerate`
    Enumerate,
    /// `description`
    Description,
}

/// Options of a list (from enumitem keys or defaults).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ListOpts {
    /// `noitemsep`/`nosep`: zero `\itemsep` and `\parsep`.
    pub no_item_sep: bool,
    /// `nosep`: also zero `\topsep`/`\partopsep`.
    pub no_sep: bool,
    /// `leftmargin=*` (`Some("*")`) or an explicit length.
    pub left_margin: Option<String>,
    /// `rightmargin=..` (a kernel `list`'s `\rightmargin`).
    pub right_margin: Option<String>,
    /// `style=nextline` for description lists.
    pub next_line: bool,
    /// `font=..` for description labels.
    pub label_font: Vec<FontDecl>,
    /// Inline list (`enumerate*`).
    pub inline: bool,
    /// Explicit `labelsep`, `itemsep`, `topsep` (length expressions).
    pub label_sep: Option<String>,
    /// `itemsep=..`
    pub item_sep: Option<String>,
    /// `topsep=..`
    pub top_sep: Option<String>,
    /// The list starts a minipage or float body (`\@minipagetrue`): `\addvspace` adds
    /// no `\topsep` above it.
    pub no_top: bool,
}

/// One `\item`.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// The label as typeset (explicit `[..]` or generated).
    pub label: Vec<Node>,
    /// The label was given explicitly (`\item[..]`).
    pub explicit: bool,
    /// The item's content.
    pub body: Vec<Node>,
    /// Extra left margin of the item's text, all its lines (the label stays where the
    /// list puts it): algorithmic's nested blocks (SPEC §5.8).
    pub indent: Option<LengthExpr>,
}

/// A float kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FloatKind {
    /// `figure`
    Figure,
    /// `table`
    Table,
    /// `lstlisting` with a caption (not a float, but captioned).
    Listing,
    /// `algorithm` (algorithm.sty's float, SPEC §5.8).
    Algorithm,
}

/// Horizontal alignment of a tabular column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ColAlign {
    /// `l`
    Left,
    /// `c`
    Center,
    /// `r`
    Right,
    /// `p{w}`: a paragraph of the given width, in a `\vtop`.
    Para,
    /// `m{w}`: a paragraph centred on the row (array's `\ar@align@mcell`).
    ParaMiddle,
    /// `b{w}`: a paragraph in a `\vbox` (baseline at its last line).
    ParaBottom,
    /// tabularx `X`
    X,
}

/// A column of a tabular preamble.
#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    /// Alignment.
    pub align: ColAlign,
    /// Width for `p{}` columns.
    pub width: Option<LengthExpr>,
    /// Material before the cell (`>{..}`), e.g. `\bfseries`, `\centering`.
    pub before: Vec<Node>,
    /// Material after the cell (`<{..}`).
    pub after: Vec<Node>,
    /// Number of `|` rules before this column.
    pub rules_before: u8,
    /// `@{..}` before this column replaces the inter-column space.
    pub sep_before: Option<Vec<Node>>,
    /// siunitx `S` column.
    pub numeric: bool,
}

/// A tabular cell.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    /// Content.
    pub content: Vec<Node>,
    /// `\multicolumn{n}{spec}{..}`: number of spanned columns and its own column spec.
    pub span: usize,
    /// The column spec of a `\multicolumn`: its column, the `|` rules and the
    /// `@{..}` after it.
    pub spec: Option<(Vec<Column>, u8, Option<Vec<Node>>)>,
}

/// A horizontal rule between tabular rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HRule {
    /// `\hline`
    Hline,
    /// `\toprule`
    Top,
    /// `\midrule`
    Mid,
    /// `\bottomrule`
    Bottom,
    /// booktabs' `\addlinespace[len]`: vertical space (default `\defaultaddspace`, .5em).
    Space(LengthExpr),
    /// `\cline{a-b}` / `\cmidrule{a-b}` (1-based inclusive columns), with trim flags.
    Partial {
        /// first column
        from: usize,
        /// last column
        to: usize,
        /// booktabs `\cmidrule` (thinner, trimmed by `(lr)`)
        booktabs: bool,
        /// `\cmidrule(l)`, `(r)`, `(lr)`: trimmed by `\cmidrulekern` on that side
        trim: (bool, bool),
    },
}

/// A tabular row.
#[derive(Clone, Debug, PartialEq)]
pub struct TabRow {
    /// Rules above the row.
    pub rules_above: Vec<HRule>,
    /// Cells.
    pub cells: Vec<Cell>,
    /// Extra space after the row (`\\[2pt]`).
    pub extra: Option<LengthExpr>,
}

/// The kind of a tabular-like environment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabularKind {
    /// `tabular`
    Tabular,
    /// `tabular*`/`tabularx` with a target width
    Wide,
    /// `longtable`
    Long,
}

/// A tabular (§5.1).
#[derive(Clone, Debug, PartialEq)]
pub struct Tabular {
    /// Kind.
    pub kind: TabularKind,
    /// Target width (`tabularx`, `tabular*`).
    pub width: Option<LengthExpr>,
    /// Vertical position `[t]`/`[b]`/`[c]`.
    pub pos: char,
    /// Columns.
    pub columns: Vec<Column>,
    /// `|` after the last column.
    pub trailing_rules: u8,
    /// `@{..}` after the last column.
    pub trailing_sep: Option<Vec<Node>>,
    /// Rows; rules after the last row are in a final row without cells.
    pub rows: Vec<TabRow>,
    /// longtable caption (`\caption` inside the table), with its number.
    pub caption: Option<Caption>,
    /// Index of the row that ends `\endfirsthead` etc. (longtable): rows before
    /// `head_end` are the first head.
    pub head_rows: usize,
    /// The target width is reached by spreading the room left between the columns
    /// (`tabular*`, as with `\extracolsep{\fill}`); `tabularx` and `tabulary` reach it only
    /// through their own column types and are otherwise of natural width.
    pub spread: bool,
}

/// A `tcolorbox` with its options (SPEC §5.8). Lengths are expressions evaluated at
/// layout; colours are xcolor expressions (`gray!5!white`).
#[derive(Clone, Debug, PartialEq)]
pub struct TcBox {
    /// The title (with `fonttitle` applied first), if any.
    pub title: Option<Vec<Node>>,
    /// The upper part.
    pub body: Vec<Node>,
    /// `colback`
    pub colback: String,
    /// `colframe`
    pub colframe: String,
    /// `coltitle`
    pub coltitle: String,
    /// `colbacktitle` (drawn when `title_filled`; default `black!50!white`)
    pub colbacktitle: String,
    /// `coltext`/`colupper`
    pub coltext: Option<String>,
    /// `leftrule`, `rightrule`, `toprule`, `bottomrule` (`boxrule` sets all four and
    /// `titlerule`)
    pub rules: [LengthExpr; 4],
    /// `titlerule`
    pub titlerule: LengthExpr,
    /// `arc` (of the interior)
    pub arc: LengthExpr,
    /// `outer arc` (`None`: `auto outer arc`, the arc plus the thinnest rule)
    pub outer_arc: Option<LengthExpr>,
    /// `boxsep`
    pub boxsep: LengthExpr,
    /// `left`, `right`, `top`, `bottom` (upper part)
    pub pad: [LengthExpr; 4],
    /// `lefttitle`, `righttitle`, `toptitle`, `bottomtitle`
    pub pad_title: [LengthExpr; 4],
    /// `before skip`, `after skip` (`beforeafter skip balanced` by default)
    pub skips: (LengthExpr, LengthExpr),
    /// The skips are the `balanced` kind (the default).
    pub balanced: bool,
    /// `width` (default `\linewidth`)
    pub width: Option<LengthExpr>,
    /// Rounded corners NW, NE, SW, SE (`rounded corners=..`, `sharp corners=..`)
    pub rounded: [bool; 4],
    /// `title filled` (set by `colbacktitle`): the title area has its own background
    pub title_filled: bool,
    /// `breakable`
    pub breakable: bool,
    /// `halign=center` etc. for the upper part
    pub center: bool,
    /// `frame hidden`: the frame is not drawn.
    pub frame_hidden: bool,
    /// `interior hidden`: the interior is not drawn.
    pub interior_hidden: bool,
    /// `oversize`: the box is wider than `\linewidth` by its rules, `boxsep` and
    /// `leftupper`/`rightupper`, and moved left by the left ones, so its text starts at
    /// the surrounding text's left edge (a `\tcbsubtitle`).
    pub oversize: bool,
}

/// A code listing of the `listings` package with its resolved keys (SPEC §5.8): the
/// lines are already split into styled segments by the language's keywords, comments
/// and strings.
#[derive(Clone, Debug, PartialEq)]
pub struct Listing {
    /// The lines (one entry per source line).
    pub lines: Vec<Vec<LstSeg>>,
    /// `\lstinline`: the segments of the only line go into the paragraph.
    pub inline: bool,
    /// `basicstyle` (font and colour declarations).
    pub basic: Vec<Node>,
    /// `numbers`: `'l'`, `'r'` or `'n'` (none).
    pub numbers: char,
    /// `numberstyle`.
    pub number_style: Vec<Node>,
    /// `numbersep`.
    pub number_sep: LengthExpr,
    /// `firstnumber`, `stepnumber`.
    pub first_number: i64,
    /// `stepnumber` (0: no numbers).
    pub step_number: i64,
    /// The frame sides drawn: top, right, bottom, left (`frame=single`, `lines`, `tb`,
    /// `trbl` letters).
    pub frame: [bool; 4],
    /// `framerule`.
    pub frame_rule: LengthExpr,
    /// `framesep`.
    pub frame_sep: LengthExpr,
    /// `rulecolor`.
    pub rule_color: Option<folio_layout::Color>,
    /// `backgroundcolor`.
    pub background: Option<folio_layout::Color>,
    /// `xleftmargin`, `xrightmargin`.
    pub margins: (LengthExpr, LengthExpr),
    /// `framexleftmargin`, `framexrightmargin`, `framextopmargin`, `framexbottommargin`.
    pub frame_margins: [LengthExpr; 4],
    /// `aboveskip`, `belowskip`.
    pub skips: (LengthExpr, LengthExpr),
    /// `columns`: `'c'` fixed, `'f'` flexible, `'u'` fullflexible.
    pub columns: char,
    /// The first `basewidth` (fixed columns).
    pub base_width: LengthExpr,
    /// `breaklines`.
    pub break_lines: bool,
    /// `breakindent`.
    pub break_indent: LengthExpr,
    /// `showstringspaces`: spaces in strings are printed as `␣`.
    pub show_string_spaces: bool,
    /// `caption` (above the listing, `captionpos=t`).
    pub caption: Option<Caption>,
}

/// One styled piece of a listing line.
#[derive(Clone, Debug, PartialEq)]
pub struct LstSeg {
    /// The style of the piece (`keywordstyle`, `commentstyle`, `stringstyle`; empty
    /// for other code), as font and colour declarations.
    pub style: Vec<Node>,
    /// The piece.
    pub content: LstContent,
}

/// The content of a listing piece.
#[derive(Clone, Debug, PartialEq)]
pub enum LstContent {
    /// Code characters, set one by one without ligatures.
    Code(String),
    /// LaTeX material (`escapeinside`, `mathescape`).
    Tex(Vec<Node>),
}

/// `wrapfigure`/`wraptable` (SPEC §5.8).
#[derive(Clone, Debug, PartialEq)]
pub struct WrapFloat {
    /// Float kind (for its caption).
    pub kind: FloatKind,
    /// `[lines]`: number of narrowed lines, if given.
    pub lines: Option<u32>,
    /// `r`/`l`/`i`/`o` (upper case: may float; treated alike).
    pub side: char,
    /// `[overhang]`
    pub overhang: Option<LengthExpr>,
    /// Width of the figure.
    pub width: LengthExpr,
    /// Content.
    pub body: Vec<Node>,
}

/// A caption.
#[derive(Clone, Debug, PartialEq)]
pub struct Caption {
    /// The label (`Figure 1`), or empty for `\caption*`.
    pub label: String,
    /// The text.
    pub text: Vec<Node>,
    /// Sub-caption (`(a)`) style.
    pub sub: bool,
    /// The float kind it numbers (for `\captionsetup[kind]`, SPEC §5.8).
    pub kind: FloatKind,
}

/// What a display-math environment is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MathEnv {
    /// Environment name (`equation`, `align*`, `\[`, ...).
    pub name: String,
    /// The AST nodes of the body (math list, or a `Rows` node for alignments).
    pub body: Vec<NodeId>,
    /// Equation numbers per row (`None`: unnumbered row).
    pub numbers: Vec<Option<String>>,
    /// Columns given to `alignat`.
    pub align: bool,
}

/// Kinds of simple block environments.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EnvKind {
    /// `quote`
    Quote,
    /// `quotation`
    Quotation,
    /// `verse`
    Verse,
    /// `center`
    Center,
    /// `flushleft`
    FlushLeft,
    /// `flushright`
    FlushRight,
}

/// A theorem-like environment instance.
#[derive(Clone, Debug, PartialEq)]
pub struct Theorem {
    /// Heading text (`Theorem 2.1`).
    pub head: String,
    /// Optional note (`[Pythagoras]`).
    pub note: Option<Vec<Node>>,
    /// amsthm style: `plain`, `definition`, `remark`, or `proof`.
    pub style: String,
    /// Body.
    pub body: Vec<Node>,
    /// A style of amsthm's `\newtheoremstyle` (`style` names it).
    pub custom: Option<Box<ThmStyle>>,
}

/// A theorem style defined by amsthm's `\newtheoremstyle` (SPEC §5.8).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThmStyle {
    /// Space above (`\thm@preskip`); empty: `\topsep`.
    pub above: String,
    /// Space below (`\thm@postskip`); empty: `\topsep`.
    pub below: String,
    /// Body font declarations.
    pub body_font: Vec<FontDecl>,
    /// Indentation of the head; empty: none.
    pub indent: String,
    /// Head font declarations (after the body font).
    pub head_font: Vec<FontDecl>,
    /// Punctuation after the head.
    pub punct: String,
    /// Space after the head: `\space`/` ` (an interword space), `\newline`, or a length.
    pub head_sep: String,
}

/// Box kinds (§5.2).
#[derive(Clone, Debug, PartialEq)]
pub enum BoxKind {
    /// `\mbox`/`\makebox[w][pos]`/`\hbox`
    Make {
        /// width
        width: Option<LengthExpr>,
        /// `l`, `c`, `r`, `s`
        pos: char,
    },
    /// `\hbox` (`to <dim>`: its own glue fills the width): in vertical mode a box on
    /// the vertical list, not a paragraph; elsewhere `Make` (SPEC §5.7).
    HBox {
        /// `to` width
        width: Option<LengthExpr>,
    },
    /// `\fbox`/`\framebox`
    Frame,
    /// `\colorbox`/`\fcolorbox` (padding like `\fbox`, frame only for `fcolorbox`)
    Color {
        /// The frame colour (`\fcolorbox`), or `None` for no frame.
        frame: Option<folio_layout::Color>,
        /// The background colour (`None`: the colour was undefined).
        bg: Option<folio_layout::Color>,
    },
    /// `\raisebox{d}`
    Raise(LengthExpr),
    /// `\parbox[pos]{w}` / `minipage`
    Par {
        /// width
        width: LengthExpr,
        /// `t`, `c`, `b`
        pos: char,
        /// `minipage` (has its own footnotes, `\parindent` 0)
        minipage: bool,
    },
    /// `\textsuperscript{..}`: `$^{\mbox{..}}$` at the script size (SPEC §5.3).
    Sup,
    /// `\centerline`/`\leftline`/`\rightline` (`c`, `l`, `r`): `\par\hbox to\hsize{..}`,
    /// a box in vertical mode and not a paragraph (SPEC §5.7).
    Line(char),
    /// `\vbox{..}` (`top`: `\vtop`): a vertical box of the current `\hsize` (SPEC §5.7).
    VBox {
        /// `\vtop`: the baseline is that of the first box.
        top: bool,
        /// `\vbox to <dim>`: the height the box's glue is set to.
        to: Option<LengthExpr>,
    },
    /// `\scalebox`/`\resizebox` (horizontal and vertical factors ×1000).
    Scale(i32, i32),
    /// `\rotatebox{deg}` (degrees anticlockwise, SPEC §6.1)
    Rotate(LengthExpr),
    /// adjustbox (`\adjustbox{keys}{..}`, the `adjustbox` environment) (SPEC §5.8).
    Adjust(Box<AdjustSpec>),
    /// `\multirow{n}{width}{..}`: centred over `n` rows, without height (SPEC §5.1).
    MultiRow {
        /// Rows spanned.
        rows: i32,
        /// Width (`None` for `*`).
        width: Option<LengthExpr>,
    },
    /// `\shortstack[pos]{a\\b}`: the lines (`l`, `c`, `r`) stacked with `\lineskip` 3pt
    /// in a `\vbox` (SPEC §5.8).
    Stack(char),
}

/// The adjustbox keys folio implements (SPEC §5.8).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AdjustSpec {
    /// `width`
    pub width: Option<LengthExpr>,
    /// `height`/`totalheight`
    pub height: Option<LengthExpr>,
    /// `max width`
    pub max_width: Option<LengthExpr>,
    /// `max height`/`max totalheight`
    pub max_height: Option<LengthExpr>,
    /// `scale` (16.16 fixed point)
    pub scale: Option<i32>,
    /// `center`
    pub center: bool,
    /// `height` is the total height (`totalheight`, `\resizebox*`); otherwise the
    /// height above the baseline, as graphicx's `height`
    pub total: bool,
}

/// Kind of a list of floats/sections.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ListOf {
    /// `\tableofcontents`
    Contents,
    /// `\listoffigures`
    Figures,
    /// `\listoftables`
    Tables,
    /// listings' `\lstlistoflistings` (its entries: `\addcontentsline{lol}`)
    Listings,
}

impl ListOf {
    /// The macro holding the list's title (`\contentsname`, ...).
    pub fn name_macro(self) -> &'static str {
        match self {
            ListOf::Contents => "contentsname",
            ListOf::Figures => "listfigurename",
            ListOf::Tables => "listtablename",
            ListOf::Listings => "lstlistlistingname",
        }
    }
}

/// A `\tableofcontents`/`\listoffigures`/`\listoftables` call: what LaTeX reads at that
/// point, the `tocdepth` counter and the list's title then (SPEC §5.4).
#[derive(Clone, Debug, PartialEq)]
pub struct ListCall {
    /// Which list.
    pub list: ListOf,
    /// `\c@tocdepth` at the call: deeper entries are not listed.
    pub depth: i64,
    /// The value of the title macro at the call (`None`: not redefined).
    pub title: Option<String>,
    /// The list sets its own heading; `false` for `\@starttoc{ext}`, whose caller (a
    /// class's redefined `\tableofcontents`) sets the heading itself (SPEC §5.8
    /// "Redefinitions").
    pub heading: bool,
}

/// A TOC/LOF/LOT line.
#[derive(Clone, Debug, PartialEq)]
pub struct TocEntry {
    /// Which list.
    pub list: ListOf,
    /// Level: -1 part, 0 chapter, 1 section, ... ; 1 for figures/tables.
    pub level: i32,
    /// Number (`2.1`), empty if unnumbered.
    pub number: String,
    /// Title.
    pub title: Vec<Node>,
    /// Plain-text title (bookmarks).
    pub plain: String,
    /// Key of the anchor whose page is shown.
    pub anchor: String,
}

/// The data a `\label` binds to (§5.5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabelInfo {
    /// The formatted counter value (`2.1`).
    pub value: String,
    /// The counter that was refstepped (`section`, `equation`, ...).
    pub counter: String,
    /// The title (for `\nameref`).
    pub name: String,
    /// Anchor key for the page lookup.
    pub anchor: String,
    /// The anchor of the refstepped counter (hyperref's link target: the heading, the
    /// caption, the theorem head ...); empty when no counter was stepped.
    pub target: String,
}

/// Title data.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TitleData {
    /// `\title`
    pub title: Option<Vec<Node>>,
    /// `\author` (split at `\and`)
    pub authors: Vec<Vec<Node>>,
    /// `\date` (`None`: `\today`)
    pub date: Option<Vec<Node>>,
    /// `\thanks` footnotes
    pub thanks: Vec<Vec<Node>>,
    /// Affiliations (`\institute`, `\affiliation`, `\address`), each with the
    /// index of the author it follows (`usize::MAX`: for all).
    pub affils: Vec<(usize, Vec<Node>)>,
    /// The abstract kept for the title block (acmart, elsarticle, revtex).
    pub abstract_body: Option<Vec<Node>>,
    /// `\keywords`.
    pub keywords: Option<Vec<Node>>,
    /// aamas's `\acmConference[short]{name}{date}{venue}{editors}`: name, date, venue,
    /// editors (the bibstrip and the copyright block, SPEC §5.7).
    pub acm_conference: Vec<Vec<Node>>,
    /// `\copyrightyear`.
    pub copyright_year: Option<String>,
    /// `\acmYear`.
    pub acm_year: Option<String>,
    /// revtex's `\collaboration{..}`s, each with the number of authors given before it
    /// (it closes their group, SPEC §5.7).
    pub collaborations: Vec<(usize, Vec<Node>)>,
    /// Material `\maketitle` sets under the author block (SPEC §5.7): acmart's
    /// `teaserfigure`, `IEEEtran`'s `\IEEEtitleabstractindextext` (transmag, compsoc
    /// journals).
    pub under_authors: Option<Vec<Node>>,
    /// acmart's top-matter metadata, for the journal formats' title block (SPEC §5.7).
    pub acm: AcmMeta,
}

/// titlesec's chapter head (`\titleformat{\chapter}[display]{format}{label}{sep}
/// {before}[after]`, `\titlespacing*{\chapter}{left}{before}{after}`; SPEC §5.8).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TitlesecChapter {
    /// The `format` declarations (label and title).
    pub format: Vec<Node>,
    /// The label prints `\chaptertitlename` before the number (`\chaptertitlename\
    /// \thechapter`); else only the number.
    pub label_name: bool,
    /// The `sep` between label and title.
    pub sep: String,
    /// The `before` code's declarations (the title only).
    pub title: Vec<Node>,
    /// `\titlespacing` before and after the head (`None`: 50pt and 40pt).
    pub spacing: Option<(LengthExpr, LengthExpr)>,
}

/// A heading level's format (SPEC §5.8, D-300): titlesec's `\titleformat{\section}
/// [shape]{format}{label}{sep}{before}[after]` and `\titlespacing`, or KOMA-Script's
/// heading fonts and `\sectionformat`. Set by `packages/titlesec.rs`,
/// `packages/bookclass/build.rs` and `build/redefs.rs`; used by
/// `typeset/blocks.rs::heading`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HeadingFormat {
    /// titlesec's shape: `hang` (default), `block`, `display`, `runin`, `leftmargin`
    /// (empty: the class's own).
    pub shape: String,
    /// The format replaces the class's heading font (titlesec); else it follows it
    /// (KOMA-Script's element fonts).
    pub reset: bool,
    /// The format declarations (font, size, colour).
    pub format: Vec<Node>,
    /// The number is printed (titlesec's label is not empty).
    pub label: bool,
    /// The space between the number and the title (titlesec's `sep`).
    pub sep: Option<LengthExpr>,
    /// Material before the title (titlesec's `before` code).
    pub before: Vec<Node>,
    /// Material after it.
    pub after: Vec<Node>,
    /// `\titlespacing`: left indent, space before and after.
    pub spacing: Option<(LengthExpr, LengthExpr, LengthExpr)>,
    /// `\titlespacing` without its star: the paragraph after the heading is indented.
    pub indent_after: bool,
    /// The number hangs into the left margin (`\makebox[0pt][r]{\thesection\hspace*{10pt}}`),
    /// this far from the title.
    pub margin_number: Option<LengthExpr>,
    /// Declarations of the number only (a `\color` in `\sectionformat`).
    pub number_format: Vec<Node>,
    /// titlesec's `before` code ends with `\MakeUppercase`: it takes the title.
    pub upper: bool,
}

/// One entry of acmart's `\addresses` list, in the order the document gives them: the
/// journal formats' author lines and the authors' addresses note are both set from it
/// (SPEC §5.7).
#[derive(Clone, Debug, PartialEq)]
pub enum AcmAddr {
    /// `\author{name}`.
    Author(Vec<Node>),
    /// `\affiliation{..}`: its parts in order, each `(command, text)`: `institution`,
    /// `department`, `streetaddress`, `city`, `state`, `postcode`, `country`, `position`.
    Affiliation(Vec<(String, Vec<Node>)>),
    /// `\email{address}`.
    Email(String),
    /// `\authornote` (`None`: the next note number) or `\authornotemark[n]`.
    NoteMark(Option<usize>),
}

/// acmart's metadata (`\setcopyright`, `\acmJournal`, `\ccsdesc`, ..) as the journal
/// formats print it (SPEC §5.7).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AcmMeta {
    /// The `\addresses` list.
    pub addresses: Vec<AcmAddr>,
    /// `\authornote` texts, numbered in order.
    pub author_notes: Vec<Vec<Node>>,
    /// `\ccsdesc[weight]{General~Specific}`: (weight, general, specific).
    pub concepts: Vec<(u32, Vec<Node>, Vec<Node>)>,
    /// `\setcopyright` (`None`: acmart's default `acmlicensed`).
    pub copyright: Option<String>,
    /// `\acmJournal` code.
    pub journal: Option<String>,
    /// `\acmVolume`, `\acmNumber`, `\acmArticle`, `\acmMonth`, `\acmDOI`, `\acmISBN`.
    pub volume: Option<String>,
    /// See `volume`.
    pub number: Option<String>,
    /// See `volume`.
    pub article: Option<String>,
    /// See `volume`.
    pub month: Option<String>,
    /// See `volume`.
    pub doi: Option<String>,
    /// See `volume`.
    pub isbn: Option<String>,
    /// `\acmConference[short]{name}{date}{venue}`.
    pub conference: Option<[Vec<Node>; 4]>,
    /// `\acmBooktitle`.
    pub booktitle: Option<Vec<Node>>,
    /// `\authorsaddresses{..}` (`None`: the addresses from the `\addresses` list).
    pub authors_addresses: Option<Vec<Node>>,
    /// `\settopmatter{printacmref=..}`, `printccs=..`.
    pub print_acmref: Option<bool>,
    /// See `print_acmref`.
    pub print_ccs: Option<bool>,
    /// `\subtitle`.
    pub subtitle: Option<Vec<Node>>,
}

/// The pre- and post-note of a citation (`\cite[pre][post]{..}`).
pub type CiteNotes = (Option<Vec<Node>>, Option<Vec<Node>>);

/// One node of the document tree.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    /// Text (Unicode; ligatures and encoding are applied at layout).
    Text(String),
    /// A logo (`\TeX`, `\LaTeX`).
    Logo(Logo),
    /// A page-dependent value of a running head (`\thepage`, `\leftmark`).
    PageVar(PageVar),
    /// Interword space.
    Space,
    /// `~`
    Tie,
    /// `\ ` (control space)
    ControlSpace,
    /// `\@`-like space-factor setting (`\@`: 3000 after a capital; `\frenchspacing`).
    SpaceFactor(i32),
    /// `\/`
    ItalicCorr,
    /// LaTeX's `\maybe@ic` (`\check@icl` at the start of a text font command,
    /// `\check@icr` after it): when the current font is upright, the italic correction
    /// of the last character, put before a trailing skip and penalty (`\sw@slant`).
    MaybeIc,
    /// A group `{..}`: declarations inside end with it.
    Group(Vec<Node>),
    /// A font declaration.
    Font(FontDecl),
    /// A paragraph declaration.
    Par(ParDecl),
    /// A character from a symbol font (`\textbullet` = cmsy 15).
    Symbol {
        /// Font family: `cmsy`, `cmmi`, `cmex`, `ts1`, `cmr`, `msam`, `msbm`.
        font: &'static str,
        /// Character code.
        code: u16,
    },
    /// An accent placed over a base (TeX `\accent`), e.g. `\v{x}` with no precomposed glyph.
    Accent {
        /// Unicode combining character of the accent (U+0301, ...).
        accent: char,
        /// The base.
        base: Vec<Node>,
    },
    /// Inline math (§5.6): the AST nodes of the formula.
    Math {
        /// Formula nodes.
        body: Vec<NodeId>,
        /// Display style (`\[..\]` inside a paragraph context).
        display: bool,
    },
    /// A reference (§5.5).
    Ref {
        /// Kind.
        kind: RefKind,
        /// Label keys (comma-separated in `\cref`).
        keys: Vec<String>,
        /// Link text for `\hyperref[key]{text}`.
        text: Option<Vec<Node>>,
    },
    /// A citation (§7).
    Cite {
        /// Command (`cite`, `citep`, `citet`, ...).
        cmd: String,
        /// Keys.
        keys: Vec<String>,
        /// Pre- and post-notes (boxed: most citations have none, and [`Node`] stays small).
        notes: Box<CiteNotes>,
    },
    /// A footnote with its formatted mark.
    Footnote {
        /// The mark (`1`, `*`).
        mark: String,
        /// The text.
        body: Vec<Node>,
        /// Inside a minipage: the note goes below the minipage.
        minipage: bool,
    },
    /// `\footnotemark` alone.
    FootnoteMark(String),
    /// A link (`\href`, `\url`, `\hyperlink`).
    Link {
        /// Target URI or `#name`.
        target: String,
        /// Link text.
        body: Vec<Node>,
    },
    /// `\url{..}`/`\path`: typewriter text with break points after `/` and `.`.
    Url(String),
    /// A URL in the roman font (`\begingroup\urlstyle{rm}\Url`: natbib's `.bbl` `\doi`
    /// with url.sty loaded): the break points of `\url`, whatever `\urlstyle` says.
    UrlRm(String),
    /// `\hypertarget` / anchors: a named destination.
    Anchor(String),
    /// A `SyncTeX` point (SPEC §9.4): the following text starts at this byte of the
    /// parsed source. Only with `BuildOptions::sync`; it produces no output.
    Sync(u32),
    /// A colour declaration (xcolor/colortbl, SPEC §5.9).
    Color(ColorDecl),
    /// An image (`\includegraphics`).
    Image {
        /// Path as written.
        path: String,
        /// Key-value options.
        opts: Vec<(String, String)>,
    },
    /// `\hspace{..}` (`star`: not discarded at line breaks).
    HSpace {
        /// Amount.
        len: LengthExpr,
        /// `\hspace*`
        star: bool,
    },
    /// Fill glue: `\hfill` (order 2 = fill), `\hfil` (order 1), `\hss`.
    HFill(u8),
    /// Inline kern (`\,` = thinspace, `\quad`, ...), as a length expression.
    Kern(LengthExpr),
    /// `\\`, `\newline`, `\linebreak` (with optional extra space).
    LineBreak {
        /// Extra vertical space.
        space: Option<LengthExpr>,
        /// `\\*`: no page break after.
        star: bool,
    },
    /// A penalty (`\nolinebreak`, `\allowbreak`, `\linebreak[n]`).
    Penalty(i32),
    /// A page-break penalty between lines (`\pagebreak[n]` for n < 4, SPEC §6.3); in a
    /// paragraph it is dropped (LaTeX's `\vadjust`).
    PageBreak(i32),
    /// `\smallbreak`/`\medbreak`/`\bigbreak` after its `\par`: when the last skip is
    /// smaller than `len`, `\removelastskip \penalty p \vskip len` (SPEC §6.3).
    SkipBreak {
        /// The penalty (`-50`, `-100`, `-200`).
        penalty: i32,
        /// The skip (`\smallskipamount`, ..).
        len: LengthExpr,
    },
    /// A box (§5.2).
    Box {
        /// Kind.
        kind: BoxKind,
        /// Content.
        body: Vec<Node>,
    },
    /// `\rule[raise]{w}{h}`.
    Rule {
        /// Raise (boxed: rare, and [`Node`] stays small).
        raise: Option<Box<LengthExpr>>,
        /// Width.
        width: LengthExpr,
        /// Height.
        height: LengthExpr,
    },
    /// `\label{key}`: records the page of this position (§7).
    Label(String),
    /// `\noindent`
    NoIndent,
    /// `\indent`
    Indent,
    /// `\leavevmode`: starts a paragraph (with its indentation) in vertical mode,
    /// nothing in a paragraph (SPEC §5.1).
    LeaveVMode,
    /// A paragraph break (blank line, `\par`).
    ParBreak,
    /// Length assignment, evaluated at layout (scoped to the group, §4.5).
    SetLength {
        /// Register name without backslash.
        name: String,
        /// Expression.
        value: LengthExpr,
        /// `\addtolength`
        add: bool,
    },
    /// Hyphenation language change (babel).
    Language(String),
    /// `\markboth{l}{r}` / `\markright{r}`: running-head marks.
    Mark {
        /// Left mark (`None` for `\markright`).
        left: Option<String>,
        /// Right mark.
        right: String,
    },
    /// Inline list (`enumerate*`) or an inline label sequence.
    Inline(Vec<Node>),
    /// `\nicefrac{num}{den}` (SPEC §5.8).
    NiceFrac {
        /// Numerator.
        num: Vec<Node>,
        /// Denominator.
        den: Vec<Node>,
    },

    /// A heading (`\section` etc.).
    Heading(Box<Heading>),
    /// `\vspace{..}` (star: kept at page tops) and `\smallskip` etc.
    VSpace {
        /// Amount.
        len: LengthExpr,
        /// `\vspace*`
        star: bool,
    },
    /// The primitive `\vskip` (`add`: LaTeX's `\addvspace`, the larger of the last skip
    /// and this one); unlike `\vspace` no `\vskip\z@skip` follows (SPEC §4.5).
    VSkip {
        /// Amount.
        len: LengthExpr,
        /// `\addvspace`
        add: bool,
    },
    /// `\vfill`/`\vfil`.
    VFill,
    /// A list.
    List {
        /// Kind.
        kind: ListKind,
        /// Nesting depth of this list kind (1-based) and overall list depth.
        depth: (u8, u8),
        /// Items.
        items: Vec<Item>,
        /// Options (boxed: [`Node`] stays small).
        opts: Box<ListOpts>,
    },
    /// A float.
    Float {
        /// Kind.
        kind: FloatKind,
        /// Placement specifier as written (`htbp`, `H`, `!t`).
        placement: String,
        /// Content (captions inside are [`Node::Caption`]).
        body: Vec<Node>,
        /// `figure*`
        wide: bool,
    },
    /// A caption, inside a float or minipage.
    Caption(Caption),
    /// A tabular.
    Tabular(Box<Tabular>),
    /// Display math (§5.6).
    DisplayMath(Box<MathEnv>),
    /// Verbatim text (`verbatim`, `lstlisting`).
    Verbatim {
        /// Lines.
        text: String,
        /// Listing options: numbers on the left, frame.
        listing: bool,
        /// Inline (`\verb`, `\lstinline`).
        inline: bool,
    },
    /// A `listings` code listing (`lstlisting`, `\lstinline`, SPEC §5.8).
    Listing(Box<Listing>),
    /// A block environment.
    Env {
        /// Kind.
        kind: EnvKind,
        /// Body.
        body: Vec<Node>,
    },
    /// A theorem-like environment.
    Theorem(Box<Theorem>),
    /// A `tcolorbox` (or an environment from `\newtcolorbox`) (SPEC §5.8).
    TcBox(Box<TcBox>),
    /// `wrapfigure`/`wraptable` (SPEC §5.8): a box the following paragraphs flow around.
    Wrap(Box<WrapFloat>),
    /// `\maketitle`.
    TitleBlock(Box<TitleData>),
    /// `abstract`.
    Abstract(Vec<Node>),
    /// `\tableofcontents`, `\listoffigures`, `\listoftables`.
    ListOf(ListCall),
    /// The bibliography.
    Bibliography(Vec<BibItem>),
    /// `\printindex` (the entries are in [`Document::index`]).
    Index,
    /// `\newpage`, `\pagebreak`.
    NewPage,
    /// `\clearpage` (flushes floats); `double` for `\cleardoublepage`.
    ClearPage {
        /// `\cleardoublepage`
        double: bool,
    },
    /// nextpage's `\cleartooddpage` (`odd`) and `\cleartoevenpage`: `\clearpage`, then
    /// a blank page if the next page would be even (odd), in one- and two-sided
    /// documents alike.
    ClearTo {
        /// To an odd page.
        odd: bool,
    },
    /// placeins' `\FloatBarrier`: `\clearpage` if floats are waiting (bottom or
    /// deferred ones), else nothing.
    FloatBarrier,
    /// `\pagestyle` / `\thispagestyle`.
    PageStyle {
        /// Style name.
        style: String,
        /// `\thispagestyle`.
        this_page: bool,
    },
    /// `\pagenumbering{style}` (resets the page counter).
    PageNumbering(String),
    /// `\setcounter{page}{n}`.
    SetPage(i32),
    /// `\enlargethispage{l}` (SPEC §6.3).
    EnlargePage(LengthExpr),
    /// `\newgeometry{..}` / `\restoregeometry` (`None`).
    Geometry(Option<String>),
    /// `\twocolumn[top]` / `\onecolumn` (SPEC §6.3 item 5): `top` is the optional
    /// full-width material of `\twocolumn` (`\@topnewpage`).
    Columns {
        /// 1 or 2.
        n: u8,
        /// The optional argument of `\twocolumn`.
        top: Vec<Node>,
    },
    /// revtex's `\onecolumngrid` (1) / `\twocolumngrid` (2), ltxgrid's page grid
    /// (SPEC §6.3 item 5): the column mode changes where it is read, without a new page.
    ColumnGrid(u8),
    /// A multi-column region (`multicols`, SPEC §6.3 item 5).
    MultiCols {
        /// Number of columns.
        n: u8,
        /// Text before (`[\section{..}]`).
        pre: Vec<Node>,
        /// Body.
        body: Vec<Node>,
        /// `multicols*`: the last columns are not balanced.
        star: bool,
    },
    /// multicol's `\columnbreak`.
    ColumnBreak,
    /// A `picture` environment (SPEC §5.4).
    Picture(Box<crate::packages::picture::Picture>),
    /// `\marginpar[left]{right}` / `\marginnote{..}` (SPEC §5.4): a note in the margin
    /// beside the current line; `left` is the text for the left margin.
    MarginNote {
        /// The text for a note in the left margin (`\marginpar`'s optional argument).
        left: Option<Vec<Node>>,
        /// The text.
        body: Vec<Node>,
    },
    /// beamer material: slides, cover marks, colour boxes, item marks, navigation
    /// (SPEC §5.10, ADR-0014).
    Beamer(Box<crate::packages::beamer::BNode>),
    /// A TikZ picture (`tikzpicture`, `\tikz`, SPEC §5.11): an inline box.
    Tikz(Box<crate::packages::tikz::Picture>),
    /// An xy-pic `\xymatrix` (SPEC §5.8): an inline box.
    XyMatrix(Box<crate::packages::xy::Matrix>),
    /// `\hangindent`: the paragraph that ends next hangs by this much after its first
    /// line (SPEC §5.4).
    HangIndent(LengthExpr),
    /// `\sbox\@tempboxa{probe}\ifdim\wd\@tempboxa<max narrow\else wide\fi` (SPEC §5.4):
    /// the class-code idiom that picks a layout by the natural width of some material.
    IfNarrower(Box<IfNarrower>),
}

/// The parts of [`Node::IfNarrower`].
#[derive(Clone, Debug, PartialEq)]
pub struct IfNarrower {
    /// The material whose natural width is tested (typeset in a scratch box, not output).
    pub probe: Vec<Node>,
    /// The width it is compared with.
    pub max: LengthExpr,
    /// Output when the probe is narrower than `max`.
    pub narrow: Vec<Node>,
    /// Output otherwise.
    pub wide: Vec<Node>,
}

/// A bibliography entry.
#[derive(Clone, Debug, PartialEq)]
pub struct BibItem {
    /// Label (`1`, `Knu84`).
    pub label: String,
    /// Key.
    pub key: String,
    /// Formatted text.
    pub text: Vec<Node>,
}

/// Running-head and footer definitions (fancyhdr, §9.1).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FancyHdr {
    /// Header fields: (selector like `LE`, `RO`, `C`, content).
    pub head: Vec<(String, Vec<Node>)>,
    /// Footer fields.
    pub foot: Vec<(String, Vec<Node>)>,
    /// `\headrulewidth`.
    pub head_rule: Option<String>,
    /// `\footrulewidth`.
    pub foot_rule: Option<String>,
}

/// Document class data (§5.7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClassInfo {
    /// Class name (`article`, `report`, `book`, `amsart`).
    pub name: String,
    /// Base font size in pt (10, 11, 12).
    pub size: u8,
    /// Class options as written.
    pub options: Vec<String>,
    /// `twoside`.
    pub twoside: bool,
    /// `twocolumn`.
    pub twocolumn: bool,
    /// Paper (`a4paper`, `letterpaper`, `a5paper`, ...).
    pub paper: String,
    /// `titlepage` (default for report/book).
    pub titlepage: bool,
    /// `openright` (book).
    pub openright: bool,
    /// The class family beyond the standard class `name` is laid out as (SPEC §5.7):
    /// memoir, KOMA-Script, AMS.
    pub family: ClassFamily,
}

/// A book-class family laid out as one of the standard classes (`book`, `report`,
/// `article`) plus its own geometry, headings and page styles (SPEC §5.7,
/// `packages/bookclass/`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClassFamily {
    /// `article`, `report`, `book` and the conference class modules.
    #[default]
    Standard,
    /// memoir (default layout, chapter style and page styles).
    Memoir,
    /// KOMA-Script (`scrbook`, `scrreprt`, `scrartcl`; kaobook builds on `scrbook`):
    /// the typearea layout.
    Koma(KomaLayout),
    /// `amsbook` (and `amsart` geometry).
    Ams,
    /// `tufte-book` and `tufte-handout`: a narrow text block beside a wide margin that
    /// takes the footnotes (sidenotes), citations and margin figures
    /// (`packages/tufte.rs`).
    Tufte,
}

/// The typearea options of a KOMA-Script class.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KomaLayout {
    /// `DIV=n` (`None`: the default for the font size).
    pub div: Option<u16>,
    /// `BCOR` in sp.
    pub bcor: i32,
    /// `headinclude`.
    pub head_include: bool,
    /// `footinclude`.
    pub foot_include: bool,
    /// `chapterprefix` (the "Chapter n" line above the title).
    pub chapter_prefix: bool,
    /// `numbers=noenddot`/`enddot` (`true`: a dot after the heading numbers).
    pub enddot: bool,
}

impl ClassFamily {
    /// The KOMA-Script layout, if this is a KOMA class.
    pub fn koma(&self) -> Option<&KomaLayout> {
        match self {
            ClassFamily::Koma(k) => Some(k),
            _ => None,
        }
    }
}

impl ClassInfo {
    /// `true` for the classes with chapters (report, book): chapter-relative counters,
    /// `\chapter` headings, title pages, the bibliography as a chapter.
    pub fn has_chapters(&self) -> bool {
        matches!(self.name.as_str(), "report" | "book")
    }
}

/// A colour declaration (SPEC §5.9). Colours are resolved when the document is built,
/// in document order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ColorDecl {
    /// `\color`: the text colour until the end of the enclosing group.
    Text(folio_layout::Color),
    /// `\cellcolor` (colortbl): the background of the current tabular cell.
    Cell(folio_layout::Color),
    /// `\rowcolor`: the background of the current row.
    Row(folio_layout::Color),
    /// `\columncolor` (in `>{..}`): the background of the column's cells.
    Column(folio_layout::Color),
    /// `\rowcolors{start}{odd}{even}`: alternating backgrounds for the rows of the
    /// following tabulars in the group, from row `start` (1-based).
    RowColors {
        /// First coloured row.
        start: u32,
        /// Colour of odd rows.
        odd: Option<folio_layout::Color>,
        /// Colour of even rows.
        even: Option<folio_layout::Color>,
    },
    /// `\arrayrulecolor`: the colour of tabular rules.
    ArrayRule(folio_layout::Color),
    /// `\pagecolor` (`None`: `\nopagecolor`).
    Page(Option<folio_layout::Color>),
}

/// Packages and preamble settings that influence layout.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    /// titlesec's `\titleformat{\chapter}[display]` and `\titlespacing*{\chapter}`
    /// (SPEC §5.8), read by `packages/titlesec.rs`.
    pub titlesec_chapter: Option<TitlesecChapter>,
    /// The format of a heading level below the chapter (1 `\section` .. 4
    /// `\paragraph`): titlesec's `\titleformat`/`\titlespacing`, KOMA-Script's
    /// `\setkomafont`/`\addtokomafont` and `\sectionformat` (SPEC §5.8, D-300).
    pub heading_formats: BTreeMap<i32, HeadingFormat>,
    /// The date `\today` prints, as (year, month, day): `BuildOptions::today`
    /// (SPEC §5.5; also the default `\date` of `\maketitle`).
    pub today: (i32, u32, u32),
    /// Loaded packages with their options.
    pub packages: BTreeMap<String, Vec<String>>,
    /// Font encoding (`OT1` or `T1`).
    pub encoding: String,
    /// `lmodern` loaded.
    pub lmodern: bool,
    /// geometry options (accumulated).
    pub geometry: Vec<(String, String)>,
    /// memoir's page-layout commands of the preamble, in order (`\settypeblocksize`,
    /// `\setlrmargins`, ..., `\checkandfixthelayout`): name and argument sources
    /// (SPEC §5.7, `packages::bookclass::memoir_layout`).
    pub memoir_layout: Vec<(String, Vec<String>)>,
    /// fullpage: the margin (`1in`, `1.5cm` with `cm`) and whether the head (`headings`,
    /// `myheadings`) and the foot (not `empty`) keep their room (SPEC §5.8).
    pub fullpage: Option<(String, bool, bool)>,
    /// Main babel language.
    pub language: String,
    /// The words of the document's `\hyphenation{..}` lists (SPEC §6.2): exceptions of
    /// the main language.
    pub hyphenation: Vec<String>,
    /// The current `\pagestyle` (while building: the last one seen).
    pub page_style: String,
    /// The `\pagestyle` in effect at `\begin{document}`.
    pub start_page_style: String,
    /// fancyhdr data.
    pub fancy: FancyHdr,
    /// `\graphicspath` entries.
    pub graphics_path: Vec<String>,
    /// Lengths set in the preamble (`\setlength`), in order.
    pub lengths: Vec<(String, LengthExpr, bool)>,
    /// Macros that hold names/values (`\contentsname`, `\headrulewidth`, ...).
    pub names: BTreeMap<String, String>,
    /// hyperref `pdftitle` etc.
    pub pdf_info: BTreeMap<String, String>,
    /// hyperref is loaded.
    pub hyperref: bool,
    /// The body prints a page value of the layout (`\pageref`, a page list, the
    /// index, a `\marginpar` with a left text): the layout records checkpoints for an
    /// incremental re-layout (SPEC §7).
    pub page_reads: bool,
    /// `\frenchspacing`.
    pub french_spacing: bool,
    /// The class's interword glue for its roman fonts (`ClassModule::interword`).
    pub interword: Option<[u16; 6]>,
    /// `\flushbottom` (`Some(true)`) or `\raggedbottom` (`Some(false)`), the last one
    /// given; `None`: the class default (SPEC §6.3 item 1).
    pub flush_bottom: Option<bool>,
    /// `parskip` package.
    pub parskip: bool,
    /// A package or the preamble redefined `\normalsize` without `\let\@listi\@listI`
    /// (neurips, iclr): first-level lists keep the `\topsep`/`\itemsep`/`\parsep`
    /// assigned in the preamble (SPEC §5.8).
    pub normalsize_keeps_listi: bool,
    /// `\captionsetup[kind]{keys}` (kind `""` for all floats), in order (SPEC §5.8).
    pub caption: Vec<(String, String, String)>,
    /// Named colours and xcolor options, as defined at the end of the document
    /// (layout-time colour expressions such as tcolorbox keys use it; SPEC §5.9).
    pub colors: crate::color::ColorTable,
    /// The bibliography request (SPEC §7.1).
    pub bib: BibRequest,
    /// Size-table entries replaced by a class or package (`\renewcommand\small{\@setfontsize
    /// \small\@ixpt\@xpt}`, SPEC §5.8): size index → (font size, `\baselineskip`) in sp.
    pub size_overrides: BTreeMap<usize, (i32, i32)>,
    /// Heading parameters replaced by `\@startsection` definitions (§5.8), per level.
    pub section_styles: BTreeMap<i32, crate::class::SectionStyle>,
    /// What a native conference/journal class module adds (SPEC §5.7).
    pub class_style: crate::classes::ClassStyle,
    /// A submission line-number ruler in the left margin (SPEC §6.3 item 6).
    pub ruler: Option<crate::classes::Ruler>,
    /// A beamer presentation (SPEC §5.10): what the slide layout needs.
    pub beamer: Option<Box<crate::packages::beamer::BeamerDoc>>,
    /// The parameters read from redefinitions of kernel commands that native code
    /// implements (SPEC §5.8 "Redefinitions", ADR-0017).
    pub kernel: KernelRedefs,
}

/// What a class, a package or the preamble redefined of the kernel commands folio
/// implements natively, read into parameters of the native implementation (SPEC §5.8
/// "Redefinitions", ADR-0017; the readers are `build/redefs.rs`). `None`/empty: the
/// kernel's definition.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KernelRedefs {
    /// `\@makefnmark`: the footnote mark in the text.
    pub fn_mark: Option<FnMark>,
    /// `\@makefntext`: the mark and indentation of the footnote text.
    pub fn_text: Option<FnText>,
    /// `\@seccntformat`: the text after a heading number and the space after it, in
    /// thousandths of an em.
    pub seccnt: Option<(String, i32)>,
    /// `\l@<name>` defined as `\@dottedtocline{level}{indent}{numwidth}`, by entry name
    /// (`section`, `figure`): the indent and number width as length expressions.
    pub toc_lines: BTreeMap<String, (String, String)>,
    /// `\@biblabel`: the text before and after the label (`[`, `]`).
    pub biblabel: Option<(String, String)>,
    /// `\@makecaption` of the kernel's shape: the caption's size command and the text
    /// between the label and the caption text (`:`, `.`, or none).
    pub caption: Option<(Option<Size>, String)>,
    /// `\fnum@figure`/`\fnum@table` as `\textbf{\figurename~\thefigure}`: the label's
    /// font.
    pub fnum_font: Option<Vec<FontDecl>>,
}

/// A footnote mark as `\@makefnmark` sets it (SPEC §5.8 "Redefinitions").
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FnMark {
    /// The mark takes no width (`\hbox to\z@{..\hss}`, `\rlap`).
    pub zero_width: bool,
    /// Raised at script size (`\textsuperscript`, `$^{..}$`); else in the current font.
    pub superscript: bool,
    /// Text around `\@thefnmark` (`(`, `)`).
    pub before: String,
    /// See `before`.
    pub after: String,
}

/// The start of a footnote's text as `\@makefntext` sets it (SPEC §5.8 "Redefinitions").
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FnText {
    /// `\parindent` of the note's later paragraphs (`1em`).
    pub parindent: Option<String>,
    /// The box the mark is set in: width and whether it is flush right (`\hss` before
    /// the mark); `None`: the mark at its natural width.
    pub mark_box: Option<(String, bool)>,
    /// The note is set from `\@makefnmark` (the in-text mark's style), not from its own
    /// superscript.
    pub uses_makefnmark: bool,
}

impl Document {
    /// Equation numbers on the left (SPEC §6.2): the `leqno` class or amsmath option, and
    /// amsart's default (`reqno` turns it off).
    pub fn leqno(&self) -> bool {
        let o = &self.class.options;
        let has = |k: &str| o.iter().any(|x| x == k);
        let ams = self
            .settings
            .packages
            .get("amsmath")
            .is_some_and(|v| v.iter().any(|x| x == "leqno"));
        has("leqno") || ams || (self.class.name == "amsart" && !has("reqno"))
    }
}

/// What the document asks of the bibliography stage (SPEC §7.1): the `\citation`s,
/// `\bibstyle` and `\bibdata` BibTeX would read from the `.aux`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BibRequest {
    /// Cite keys in source order (`*` for `\nocite{*}`).
    pub cites: Vec<String>,
    /// The first `\bibliographystyle`: BibTeX reads the first `\bibstyle` of the
    /// `.aux` (a later one is its error "Illegal, another \bibstyle command").
    pub style: Option<String>,
    /// The last `\bibliographystyle`: natbib runs every `\bibstyle` of the `.aux`, so
    /// the last one's punctuation (`\bibstyle@<style>`) is in force.
    pub punct_style: Option<String>,
    /// The `\bibliography{a,b}` databases.
    pub files: Vec<String>,
    /// Byte range of the `\bibliography` command in the source.
    pub span: Option<(u32, u32)>,
    /// The request is biblatex's `\printbibliography`: the entries come from the
    /// document's biblatex `.bbl` (SPEC §7.1, D-211).
    pub biblatex: bool,
    /// The labels of `\bibitem`s, by key.
    pub labels: BTreeMap<String, BibLabel>,
    /// Every `\bibitem` had a natbib author–year label.
    pub author_year: bool,
    /// natbib's `\setcitestyle` keys and `\bibpunct` arguments, in order, as
    /// `(key, value)` (`\bibpunct`: `open`, `close`, `citesep`, `mode`, `aysep`,
    /// `yysep`); they override `\bibliographystyle`'s punctuation (SPEC §7.1).
    pub cite_style: Vec<(String, String)>,
    /// The argument of `\begin{thebibliography}{99}`: the widest label, whose
    /// `\@biblabel` width is `\labelwidth` (numeric labels).
    pub widest: Option<Vec<Node>>,
}

/// The label of one `\bibitem` (SPEC §7.1).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BibLabel {
    /// The number (`1`) or the explicit label of a plain `\bibitem[..]`.
    pub num: Vec<Node>,
    /// natbib short author list (`Knuth`, `Akata et~al.`).
    pub short: Vec<Node>,
    /// natbib year (`2023`, `2025a`).
    pub year: Vec<Node>,
    /// natbib long author list.
    pub long: Option<Vec<Node>>,
}

/// A document (the result of [`crate::build::build`]).
#[derive(Clone, Debug)]
pub struct Document {
    /// Class.
    pub class: ClassInfo,
    /// Settings from the preamble.
    pub settings: Settings,
    /// Body content.
    pub body: Vec<Node>,
    /// Labels.
    pub labels: BTreeMap<String, LabelInfo>,
    /// TOC/LOF/LOT entries in document order.
    pub toc: Vec<TocEntry>,
    /// Citation labels (key → label text).
    pub citations: BTreeMap<String, String>,
    /// `\index` entries in document order.
    pub index: Vec<IndexEntry>,
}

/// One `\index{..}` (makeindex syntax: `sort@display!sub|encap`).
#[derive(Clone, Debug, PartialEq)]
pub struct IndexEntry {
    /// Levels: (sort key, display nodes).
    pub levels: Vec<(String, Vec<Node>)>,
    /// `|textbf` → `Some("textbf")`; `|see{x}` → `Some("see")`.
    pub encap: Option<String>,
    /// The argument of `see`/`seealso`.
    pub see: Option<String>,
    /// Anchor whose page is the entry's page.
    pub anchor: String,
}

impl Node {
    /// `true` for block-level nodes (§5.1).
    pub fn is_block(&self) -> bool {
        matches!(
            self,
            Node::Heading(_)
                | Node::VSpace { .. }
                | Node::VSkip { .. }
                | Node::VFill
                | Node::List { .. }
                | Node::Float { .. }
                | Node::Tabular(_)
                | Node::DisplayMath(_)
                | Node::Env { .. }
                | Node::Theorem(_)
                | Node::TitleBlock(_)
                | Node::Abstract(_)
                | Node::ListOf(_)
                | Node::Bibliography(_)
                | Node::Index
                | Node::NewPage
                | Node::ClearPage { .. }
                | Node::ClearTo { .. }
                | Node::FloatBarrier
                | Node::Geometry(_)
                | Node::Columns { .. }
                | Node::ColumnGrid(_)
                | Node::MultiCols { .. }
                | Node::ColumnBreak
        ) || matches!(self, Node::Verbatim { inline: false, .. })
            || matches!(self, Node::Beamer(b) if matches!(**b, crate::packages::beamer::BNode::Slide(_)))
    }
}

/// The nodes with their text in capitals (`\MakeTextUppercase`: text only, commands
/// and math untouched).
pub fn uppercase_nodes(nodes: &[Node]) -> Vec<Node> {
    nodes
        .iter()
        .map(|n| match n {
            Node::Text(t) => Node::Text(t.to_uppercase()),
            Node::Group(c) => Node::Group(uppercase_nodes(c)),
            other => other.clone(),
        })
        .collect()
}

/// Plain text of a node list (for bookmarks, `\nameref`, marks).
pub fn plain_text(nodes: &[Node]) -> String {
    let mut s = String::new();
    plain_into(nodes, &mut s);
    s.trim().to_string()
}

fn plain_into(nodes: &[Node], s: &mut String) {
    for n in nodes {
        match n {
            Node::Text(t) => s.push_str(t),
            Node::Logo(l) => s.push_str(l.plain()),
            Node::Space | Node::Tie | Node::ControlSpace => {
                if !s.ends_with(' ') {
                    s.push(' ');
                }
            }
            Node::Group(c) | Node::Inline(c) => plain_into(c, s),
            Node::Box { body, .. } | Node::Link { body, .. } => plain_into(body, s),
            Node::Beamer(b) => {
                if let crate::packages::beamer::BNode::ColorBox(c) = &**b {
                    plain_into(&c.body, s);
                }
            }
            Node::Url(u) | Node::UrlRm(u) => s.push_str(u),
            Node::Accent { base, .. } => plain_into(base, s),
            _ => {}
        }
    }
}

impl Document {
    /// A readable dump of the tree for snapshot tests.
    pub fn dump(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "class {} {}pt {:?}",
            self.class.name, self.class.size, self.class.options
        );
        if !self.settings.packages.is_empty() {
            let p: Vec<&str> = self.settings.packages.keys().map(String::as_str).collect();
            let _ = writeln!(out, "packages {}", p.join(","));
        }
        for n in &self.body {
            dump_node(n, 0, &mut out);
        }
        for (k, v) in &self.labels {
            let _ = writeln!(out, "label {k} = {} ({})", v.value, v.counter);
        }
        for e in &self.toc {
            let _ = writeln!(
                out,
                "toc {:?} {} {:?} {:?}",
                e.list, e.level, e.number, e.plain
            );
        }
        out
    }
}

fn dump_list(label: &str, nodes: &[Node], depth: usize, out: &mut String) {
    let pad = "  ".repeat(depth);
    let _ = writeln!(out, "{pad}{label}:");
    for n in nodes {
        dump_node(n, depth + 1, out);
    }
}

fn dump_node(n: &Node, depth: usize, out: &mut String) {
    let pad = "  ".repeat(depth);
    match n {
        Node::Group(c) => dump_list("Group", c, depth, out),
        Node::Inline(c) => dump_list("Inline", c, depth, out),
        Node::Heading(h) => {
            let _ = writeln!(
                out,
                "{pad}Heading {} {:?} {:?}",
                h.level,
                h.number,
                plain_text(&h.title)
            );
        }
        Node::List {
            kind, items, opts, ..
        } => {
            let _ = writeln!(out, "{pad}List {kind:?} inline={}", opts.inline);
            for it in items {
                let _ = writeln!(out, "{pad}  Item {:?}", plain_text(&it.label));
                for b in &it.body {
                    dump_node(b, depth + 2, out);
                }
            }
        }
        Node::Float {
            kind,
            placement,
            body,
            ..
        } => dump_list(&format!("Float {kind:?} [{placement}]"), body, depth, out),
        Node::Caption(c) => {
            let _ = writeln!(out, "{pad}Caption {:?} {:?}", c.label, plain_text(&c.text));
        }
        Node::Env { kind, body } => dump_list(&format!("Env {kind:?}"), body, depth, out),
        Node::Theorem(t) => dump_list(&format!("Theorem {:?}", t.head), &t.body, depth, out),
        Node::Box { kind, body } => dump_list(&format!("Box {kind:?}"), body, depth, out),
        Node::Footnote { mark, body, .. } => {
            dump_list(&format!("Footnote {mark}"), body, depth, out);
        }
        Node::Link { target, body } => dump_list(&format!("Link {target}"), body, depth, out),
        Node::Abstract(b) => dump_list("Abstract", b, depth, out),
        Node::MultiCols { body, .. } => dump_list("MultiCols", body, depth, out),
        Node::Beamer(b) => match &**b {
            crate::packages::beamer::BNode::Slide(sl) => {
                let _ = writeln!(
                    out,
                    "{pad}Slide {}.{} {:?}",
                    sl.frame,
                    sl.slide,
                    plain_text(&sl.title)
                );
                for n in &sl.body {
                    dump_node(n, depth + 1, out);
                }
            }
            crate::packages::beamer::BNode::ColorBox(c) => {
                dump_list(&format!("ColorBox {:?}", c.bg), &c.body, depth, out);
            }
            other => {
                let _ = writeln!(out, "{pad}Beamer {other:?}");
            }
        },
        Node::TitleBlock(t) => {
            // keep: the class-module fields only when set (older dumps stay as they were)
            let base = format!(
                "TitleData {{ title: {:?}, authors: {:?}, date: {:?}, thanks: {:?}",
                t.title, t.authors, t.date, t.thanks
            );
            let extra = if t.affils.is_empty() && t.abstract_body.is_none() && t.keywords.is_none()
            {
                String::new()
            } else {
                format!(
                    ", affils: {:?}, abstract_body: {:?}, keywords: {:?}",
                    t.affils, t.abstract_body, t.keywords
                )
            };
            let _ = writeln!(out, "{pad}TitleBlock({base}{extra} }})");
        }
        Node::Columns { n, top } if top.is_empty() => {
            let _ = writeln!(out, "{pad}Columns({n})");
        }
        Node::Columns { n, top } => dump_list(&format!("Columns({n})"), top, depth, out),
        Node::ColumnGrid(n) => {
            let _ = writeln!(out, "{pad}ColumnGrid({n})");
        }
        Node::Tabular(t) => {
            let _ = writeln!(
                out,
                "{pad}Tabular {:?} cols={} rows={}",
                t.kind,
                t.columns.len(),
                t.rows.len()
            );
            for r in &t.rows {
                let cells: Vec<String> = r.cells.iter().map(|c| plain_text(&c.content)).collect();
                let _ = writeln!(out, "{pad}  Row {:?} rules={}", cells, r.rules_above.len());
            }
        }
        Node::DisplayMath(m) => {
            let _ = writeln!(out, "{pad}DisplayMath {} {:?}", m.name, m.numbers);
        }
        Node::Math { body, display } => {
            let _ = writeln!(out, "{pad}Math display={display} nodes={}", body.len());
        }
        Node::Text(t) => {
            let _ = writeln!(out, "{pad}Text {t:?}");
        }
        Node::Tikz(p) => {
            let _ = writeln!(
                out,
                "{pad}Picture opts={} statements={}",
                p.opts.len(),
                p.body.len()
            );
        }
        Node::XyMatrix(m) => {
            let _ = writeln!(out, "{pad}{}", m.dump());
        }
        Node::ListOf(c) => {
            let _ = writeln!(out, "{pad}ListOf({:?})", c.list);
        }
        other => {
            let _ = writeln!(out, "{pad}{other:?}");
        }
    }
}
