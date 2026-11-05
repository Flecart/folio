//! Math lists (TeX's noads, TeX: The Program §680–§698).
//!
//! An [`MList`] is what TeX's math mode builds before `mlist_to_hlist`
//! (Appendix G) turns it into an hlist. The structures mirror TeX's noads
//! field by field, so the engine can follow §719–§767
//! closely.

use crate::symbols::{DelimCode, MathChar};
use folio_layout::{Glue, Node, Scaled};
use folio_syntax::NodeId;

/// A math list.
pub type MList = Vec<Item>;

/// TeX's math styles, as codes: `2·style + cramped` with D=0, T=2, S=4, SS=6.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StyleCode(pub u8);

impl StyleCode {
    /// Display style.
    pub const D: StyleCode = StyleCode(0);
    /// Text style.
    pub const T: StyleCode = StyleCode(2);
    /// Script style.
    pub const S: StyleCode = StyleCode(4);
    /// Scriptscript style.
    pub const SS: StyleCode = StyleCode(6);

    /// TeX's `cramped_style`.
    #[must_use]
    pub fn cramped(self) -> StyleCode {
        StyleCode(2 * (self.0 / 2) + 1)
    }
    /// TeX's `sub_style`.
    #[must_use]
    pub fn sub(self) -> StyleCode {
        StyleCode(2 * (self.0 / 4) + 4 + 1)
    }
    /// TeX's `sup_style`.
    #[must_use]
    pub fn sup(self) -> StyleCode {
        StyleCode(2 * (self.0 / 4) + 4 + (self.0 % 2))
    }
    /// TeX's `num_style`.
    #[must_use]
    pub fn num(self) -> StyleCode {
        StyleCode(self.0 + 2 - 2 * (self.0 / 6))
    }
    /// TeX's `denom_style`.
    #[must_use]
    pub fn denom(self) -> StyleCode {
        StyleCode(2 * (self.0 / 2) + 1 + 2 - 2 * (self.0 / 6))
    }
    /// Is the style cramped?
    pub fn is_cramped(self) -> bool {
        self.0 % 2 == 1
    }
    /// The size index: 0 text, 1 script, 2 scriptscript.
    pub fn size(self) -> usize {
        if self.0 < 4 {
            0
        } else {
            usize::from((self.0 - 2) / 2)
        }
    }
}

/// The `\limits` setting of an operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Limits {
    /// `\displaylimits` (the default): limits in display style only.
    #[default]
    Normal,
    /// `\limits`.
    Limits,
    /// `\nolimits`.
    NoLimits,
}

/// A noad field (TeX's `math_type`: `math_char`, `sub_box`, `sub_mlist`, ...).
#[derive(Clone, Debug, PartialEq, Default)]
pub enum Field {
    /// Empty.
    #[default]
    Empty,
    /// A math character.
    Char(MathChar),
    /// A math character that may ligature/kern with the next one and gets no
    /// italic correction in text fonts (`math_text_char`, set by `make_ord`).
    TextChar(MathChar),
    /// A box (an `HList` or `VList` node).
    Box(Node),
    /// A sub-mlist.
    MList(MList),
}

impl Field {
    /// `math_type(f)<>empty`.
    pub fn is_empty(&self) -> bool {
        matches!(self, Field::Empty)
    }
}

/// The kinds of noads.
#[derive(Clone, Debug, PartialEq)]
pub enum NoadKind {
    /// Ordinary.
    Ord,
    /// Large operator.
    Op(Limits),
    /// Binary operation.
    Bin,
    /// Relation.
    Rel,
    /// Opening.
    Open,
    /// Closing.
    Close,
    /// Punctuation.
    Punct,
    /// Inner.
    Inner,
    /// `\radical`.
    Radical(DelimCode),
    /// A generalized fraction (`\over`, `\atop`, `\above`, `..withdelims`).
    Fraction(Box<Fraction>),
    /// `\underline`.
    Under,
    /// `\overline`.
    Over,
    /// `\mathaccent`.
    Accent(MathChar),
    /// amsfonts' `\widehat`/`\widetilde`: the msbm accent (`large`) when
    /// the nucleus is wider than 2em in text style, else cmex's (`small`).
    WideAccent {
        /// cmex accent.
        small: MathChar,
        /// msbm accent.
        large: MathChar,
    },
    /// `\vcenter`.
    Vcenter,
    /// `\left`.
    Left(DelimCode),
    /// `\right` (or eTeX's `\middle`).
    Right {
        /// The delimiter.
        delim: DelimCode,
        /// `\middle`.
        middle: bool,
    },
}

/// A fraction noad's extra fields.
#[derive(Clone, Debug, PartialEq)]
pub struct Fraction {
    /// Rule thickness; `None` is `default_code` (`\over`).
    pub thickness: Option<Scaled>,
    /// Numerator.
    pub num: Field,
    /// Denominator.
    pub denom: Field,
    /// Left delimiter.
    pub left: DelimCode,
    /// Right delimiter.
    pub right: DelimCode,
}

/// A noad.
#[derive(Clone, Debug, PartialEq)]
pub struct Noad {
    /// Kind.
    pub kind: NoadKind,
    /// Nucleus.
    pub nucleus: Field,
    /// Superscript.
    pub sup: Field,
    /// Subscript.
    pub sub: Field,
}

impl Noad {
    /// A noad of `kind` with nucleus `nucleus` and no scripts.
    pub fn new(kind: NoadKind, nucleus: Field) -> Noad {
        Noad {
            kind,
            nucleus,
            sup: Field::Empty,
            sub: Field::Empty,
        }
    }
}

/// One item of an mlist: a noad or one of the nodes TeX allows there.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    /// A noad.
    Noad(Box<Noad>),
    /// A style change (`\displaystyle`, ...).
    Style(StyleCode),
    /// `\mathchoice`: lists for D, T, S, SS.
    Choice(Box<[MList; 4]>),
    /// `\text{..}`-style material typeset by the caller's text callback when
    /// the style is known (amsmath's `\text` is a `\mathchoice`).
    Text {
        /// The text-mode nodes.
        nodes: Vec<NodeId>,
        /// Scale with the math style (`\text`); `false` for `\mbox`.
        scaled: bool,
    },
    /// Math glue in mu (`\mskip`): converted with the current `\mu`.
    MuGlue(Glue),
    /// `\mkern`.
    MuKern(Scaled),
    /// `\nonscript`: deletes following glue or kern in script styles.
    NonScript,
    /// Any other node (glue, kern, penalty, rule, ...), passed through.
    Node(Node),
    /// A construct that needs typesetting in the style current at its
    /// position (LaTeX's `\mathpalette` constructions, arrays, ...); the
    /// engine replaces it by ordinary items.
    Deferred(Box<Deferred>),
}

/// Constructs resolved by the engine when the style is known.
#[derive(Clone, Debug, PartialEq)]
pub enum Deferred {
    /// `\phantom`, `\hphantom`, `\vphantom` (keep width `h`, height and
    /// depth `v`).
    Phantom {
        /// The content.
        content: MList,
        /// Keep the width.
        h: bool,
        /// Keep the height and depth.
        v: bool,
    },
    /// `\smash[tb]`.
    Smash {
        /// The content.
        content: MList,
        /// Zero the height.
        top: bool,
        /// Zero the depth.
        bot: bool,
    },
    /// `\sqrt[index]{radicand}` (amsmath's `\root`, with `\leftroot` and
    /// `\uproot` amounts in mu).
    Root {
        /// The index.
        index: MList,
        /// The radicand.
        radicand: MList,
        /// `\leftroot`.
        left: i32,
        /// `\uproot`.
        up: i32,
    },
    /// `\big` and friends: a delimiter of fixed size.
    Big {
        /// The delimiter.
        delim: DelimCode,
        /// The size factor in units of 1/65536 of `\big@size` (amsmath) —
        /// 1, 1.5, 2, 2.5 — or the kernel's 8.5/11.5/14.5/17.5pt.
        size: i32,
        /// The class of the resulting atom.
        kind: NoadKind,
    },
    /// An array-like alignment (`matrix`, `cases`, `array`, `aligned`, ...).
    Array(Box<ArraySpec>),
    /// `\boxed`.
    Boxed(MList),
    /// `\mathllap`, `\mathrlap`, `\mathclap`: content in a box of width 0
    /// (`align`: 0 left, 1 center, 2 right overhang).
    Lap {
        /// The content.
        content: MList,
        /// 0 `\mathllap`, 1 `\mathclap`, 2 `\mathrlap`.
        align: u8,
    },
    /// `\boldsymbol`: the content typeset with bold families.
    Bold(MList),
    /// `\pmb`: the content overprinted three times (amsbsy's `\pmb@`).
    Pmb(MList),
    /// Nested accents (`\hat{\bar x}`), placed as amsmath's `\macc@nested`
    /// does: the accents sit over an empty box the size of the nucleus,
    /// widened by twice the skew, and the nucleus is typeset after a
    /// backward kern.
    NestedAccent {
        /// The accent codes, outermost first.
        codes: Vec<MathChar>,
        /// The innermost nucleus.
        nucleus: MList,
    },
    /// `\overbrace`/`\underbrace` (with leaders made explicit).
    Brace {
        /// The content.
        content: MList,
        /// `true` for `\overbrace`.
        over: bool,
    },
    /// amsmath's `\overrightarrow` and friends (`\overarrow@`,
    /// `\underarrow@`): an arrow fill over or under the content.
    OverArrow {
        /// The content.
        content: MList,
        /// The arrow.
        fill: Fill,
        /// `\underrightarrow` etc.
        under: bool,
    },
    /// amsmath's `\xrightarrow[below]{above}` (`\ext@arrow`).
    XArrow {
        /// The arrow.
        fill: Fill,
        /// The text above.
        above: MList,
        /// The text below.
        below: MList,
        /// `\ext@arrow`'s four mu amounts (before/after the scripts, left
        /// and right padding of the width).
        mu: [i32; 4],
    },
    /// amsmath's `\sideset{pre}{post}\op`: the scripts of `pre` and `post`
    /// attached to phantoms beside the operator (`limits` are the operator's
    /// own scripts, set as limits).
    Sideset {
        /// `pre` as a math list (its scripts attach to a phantom of the
        /// operator).
        pre: MList,
        /// `post` (its scripts attach to the operator with `\nolimits`).
        post: MList,
        /// The operator.
        op: MList,
        /// The scripts written after the whole construct (sup, sub).
        limits: (Field, Field),
    },
    /// amsmath's `\dddot` (3) and `\ddddot` (4).
    Dots {
        /// The accentee.
        content: MList,
        /// Number of dots.
        n: u8,
    },
    /// The kernel's `\cong` and `\notin`: overlaid symbols.
    Overlay {
        /// 0 `\cong` (`\sim` over `=`), 1 `\notin` (`/` over `\in`).
        which: u8,
    },
    /// A box built from rows of items (`\vdots`, `\ddots`, ...) is
    /// constructed by the builder directly; this variant is a vbox of
    /// `\hbox{.}` items with the given kerns (TeX's `\vdots`).
    Vdots,
}

/// The arrow of an arrow fill (amsmath's `\arrowfill@#1#2#3`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill {
    /// `\rightarrowfill@`.
    Right,
    /// `\leftarrowfill@`.
    Left,
    /// `\leftrightarrowfill@`.
    LeftRight,
    /// `\Rightarrowfill@`.
    DoubleRight,
    /// `\Leftarrowfill@`.
    DoubleLeft,
    /// `\Leftrightarrowfill@`.
    DoubleLeftRight,
}

/// Column alignment of an array column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColAlign {
    /// `l`.
    Left,
    /// `c`.
    Center,
    /// `r`.
    Right,
}

/// What separates columns of an array.
#[derive(Clone, Debug, PartialEq)]
pub enum ColSep {
    /// `\arraycolsep` (or `\tabskip`-like glue).
    Default,
    /// `@{..}`: material (glue) instead of the separation.
    At(Vec<Node>),
}

/// The layout family of an array.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArrayKind {
    /// LaTeX's `array` (with struts; `matrix`, `cases`).
    Array,
    /// amsmath's `smallmatrix`.
    Small,
    /// amsmath's `\subarray`/`\substack`.
    Sub,
    /// amsmath's `aligned`/`split` (pairs of `rl` columns, `\minalignsep`
    /// between pairs).
    Aligned,
    /// amsmath's `alignedat` (pairs of `rl` columns, no space between pairs).
    AlignedAt,
    /// amsmath's `gathered` (one centered column).
    Gathered,
}

/// An array to typeset.
#[derive(Clone, Debug, PartialEq)]
pub struct ArraySpec {
    /// The layout family.
    pub kind: ArrayKind,
    /// The column alignments (the last repeats).
    pub cols: Vec<ColAlign>,
    /// Separator before each column and after the last (`cols.len() + 1`).
    pub seps: Vec<ColSep>,
    /// The cells.
    pub rows: Vec<Vec<MList>>,
    /// Extra space after each row (`\\[dim]`).
    pub row_skip: Vec<Scaled>,
    /// `\arraystretch` as a fraction of 65536.
    pub stretch: i32,
    /// Vertical position: `b'c'` (`\vcenter`), `b't'`, `b'b'`.
    pub pos: u8,
    /// `|` rules at each separator position (`cols.len() + 1`; empty: none).
    pub vrules: Vec<u8>,
    /// `\hline`s before each row and, last, after the last row (empty: none).
    pub hlines: Vec<u8>,
}

impl Item {
    /// A noad item.
    pub fn noad(kind: NoadKind, nucleus: Field) -> Item {
        Item::Noad(Box::new(Noad::new(kind, nucleus)))
    }
}
