//! # folio-math
//!
//! Math layout for Folio (SPEC §5.6, §6.5): TeX's Appendix G algorithm
//! (`mlist_to_hlist`, TeX: The Program §699–§767) on Folio's layout IR, with
//! LaTeX's math fonts, mathcodes and delcodes, and amsmath's displays.
//!
//! ## Pipeline
//!
//! 1. [`MathFonts::load`] loads the families (cmr, cmmi, cmsy, cmex, the math
//!    alphabets and, with amssymb, msam/msbm/eufm) at the text, script and
//!    scriptscript sizes of the document size (10/7/5pt for `10pt`,
//!    10.95/8/6pt for `11pt`, 12/8/6pt for `12pt`).
//! 2. [`MathLayout::formula`] turns a math sub-AST from `folio-syntax` (the
//!    body of a `Math` node, or of a math environment) into an hlist: the
//!    builder (`build`) translates commands into TeX's noads using the
//!    definitions of `fontmath.ltx`, `amsmath.sty` and friends, and the
//!    engine runs Appendix G on them.
//! 3. For displays, [`MathLayout::display`] places one formula (or an
//!    `equation` holding a `split`) with its equation number as TeX's
//!    `after_math` does (§1199–§1206), appending penalties, skips and the
//!    shifted boxes to the caller's [`folio_layout::VListBuilder`].
//!    [`MathLayout::align_rows`] splits an `align`/`gather`/`multline`/
//!    `flalign`/`alignat` body into [`AlignRow`]s (cells, `\tag`/`\notag`/
//!    `\label`, `\intertext`), and [`MathLayout::align`] lays the rows out as
//!    amsmath does and appends them.
//!
//! ## API for the document layer
//!
//! | need | call |
//! |---|---|
//! | inline `$..$` in a paragraph | [`MathLayout::inline`] (math nodes + break penalties) |
//! | a formula in a given style | [`MathLayout::formula`] / [`layout_formula`] |
//! | `\tag`/`\label` of a display before numbering | [`MathLayout::tags`] |
//! | `equation`, `\[..\]`, `equation*` | [`MathLayout::display`] |
//! | `align`, `gather`, `multline`, ... | [`MathLayout::align_rows`] then [`MathLayout::align`] |
//! | the noads only (tests, tools) | [`MathLayout::mlist`], [`MathLayout::typeset`] |
//!
//! The document layer owns numbering: it formats the equation number box
//! (`(1)` in the text font, amsmath's `\tagform@`) and passes it in.
//! Displays take [`DisplayParams`] (`\displaywidth`, `\displayindent`,
//! `\predisplaysize`, `leqno`), and all math takes [`MathParams`]
//! (`\thinmuskip`, the display skips, `\jot`, ...; [`MathParams::latex`]
//! gives the class values).
//!
//! ```no_run
//! use folio_layout::{FontStore, KpseResolver};
//! use folio_math::{MathConfig, MathFonts, MathLayout, MathParams, Style};
//! let kpse = KpseResolver::new("pdflatex");
//! let mut store = FontStore::new();
//! let fonts = MathFonts::load(&kpse, &mut store, MathConfig::ams_10pt()).unwrap();
//! let (_sm, ast, _d) = folio_syntax::parse_str(r"\usepackage{amsmath}$x^2+\frac{a}{b}$");
//! let math = ast.root_children().iter().copied()
//!     .find(|&n| matches!(ast.kind(n), folio_syntax::NodeKind::Math(_))).unwrap();
//! let folio_syntax::NodeKind::Math(m) = ast.kind(math) else { unreachable!() };
//! let params = MathParams::latex(10);
//! let mut ml = MathLayout::new(&ast, &fonts, &store, &params);
//! let f = ml.formula(&m.body, Style::Text, false);
//! let hbox = folio_layout::hpack(f.list, folio_layout::PackSpec::Natural,
//!     &folio_layout::PackParams::default()).node;
//! assert!(hbox.width > folio_layout::Scaled::ZERO);
//! ```
//!
//! ## Text inside math
//!
//! `\text`, `\mbox`, `\textrm` and friends are typeset by a callback that the
//! caller (folio-doc) provides with [`MathLayout::with_text`]: it receives
//! the argument's AST nodes and the size, and returns an hbox. Without a
//! callback such material is empty and a [`MathWarning::NoTextCallback`] is
//! reported.
//!
//! ## Fidelity
//!
//! The algorithms and integer arithmetic are TeX's. The oracle test
//! (`tests/oracle.rs`) compares glyph positions with pdflatex's `\showbox`
//! output for a corpus of formulas; see SPEC §6.5 for the agreement and
//! DEVIATIONS.md for the known differences.

mod build;
mod display;
mod engine;
pub mod fonts;
pub mod mlist;
pub mod params;
mod resolve;
pub mod setup;
pub mod symbols;
mod symbols_gen;

pub use display::{AlignKind, AlignLayout, AlignRow, DisplayParams, TagInfo, TagSide};
pub use fonts::{font_for, math_sizes, MathConfig, MathFonts, Size};
pub use mlist::{Field, Item, Limits, MList, Noad, NoadKind, StyleCode};
pub use params::MathParams;
pub use symbols::{Def, DelimCode, Fam, MathChar, SymbolSet};

use folio_layout::{BoxNode, FontStore, Node, NodeList};
use folio_syntax::{Ast, NodeId};

/// TeX's four math styles. Combine with a `cramped` flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Style {
    /// `\displaystyle`.
    Display,
    /// `\textstyle`.
    Text,
    /// `\scriptstyle`.
    Script,
    /// `\scriptscriptstyle`.
    ScriptScript,
}

impl Style {
    /// TeX's style code (`2·style + cramped`).
    pub fn code(self, cramped: bool) -> StyleCode {
        let base = match self {
            Style::Display => 0,
            Style::Text => 2,
            Style::Script => 4,
            Style::ScriptScript => 6,
        };
        StyleCode(base + u8::from(cramped))
    }
}

/// A request to typeset text inside math (`\text{..}`, `\mbox{..}`, ...).
#[derive(Clone, Copy, Debug)]
pub struct TextRequest<'a> {
    /// The AST nodes to typeset in text mode: the argument of `\text`, or
    /// the whole command node for font commands like `\textbf{..}` (so the
    /// callback applies the font).
    pub nodes: &'a [NodeId],
    /// The math style the text appears in.
    pub style: Style,
    /// The font size to use: the text size for display and text style, the
    /// script or scriptscript size otherwise (amsmath's `\text`); always the
    /// text size for `\mbox`/`\hbox`.
    pub size: folio_layout::Scaled,
}

/// A problem found while typesetting math. Layout never fails; these are
/// reported by the caller as diagnostics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MathWarning {
    /// A character is missing from its font (TeX's "Missing character").
    MissingChar {
        /// The TFM name.
        font: String,
        /// The character code.
        ch: u8,
    },
    /// A family has no font at a size ("\textfont 4 is undefined").
    UndefinedFamily {
        /// The family.
        fam: u8,
        /// The size.
        size: Size,
        /// The character that needed it.
        ch: u8,
    },
    /// A command is not known in math; its arguments were typeset as groups.
    UnknownCommand(String),
    /// A delimiter after `\left`, `\right`, `\big`, ... is not a delimiter.
    BadDelimiter(String),
    /// A dimension could not be read (e.g. after `\kern`).
    BadDimension(String),
    /// `\text` (or similar) was used but no text callback was given.
    NoTextCallback,
    /// Two `\over`-like commands in one group (TeX's "Ambiguous").
    AmbiguousFraction,
}

/// The result of typesetting a formula.
#[derive(Clone, Debug, PartialEq)]
pub struct Formula {
    /// The hlist (without `\mathon`/`\mathoff`).
    pub list: NodeList,
    /// `\tag`, `\notag`, `\label` found in the formula.
    pub tag: TagInfo,
    /// Problems found.
    pub warnings: Vec<MathWarning>,
}

impl Formula {
    /// The formula packed into an hbox at natural width.
    pub fn into_hbox(self) -> BoxNode {
        engine::hpack_nat(self.list)
    }
}

/// Math typesetting for one document: the AST, fonts and parameters, plus an
/// optional text callback.
pub struct MathLayout<'a, 'b> {
    pub(crate) ast: &'a Ast,
    pub(crate) fonts: &'a MathFonts,
    pub(crate) store: &'a FontStore,
    pub(crate) params: &'a MathParams,
    pub(crate) text: Option<&'b mut engine::TextFn<'a>>,
}

impl std::fmt::Debug for MathLayout<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MathLayout")
            .field("params", self.params)
            .field("has_text_callback", &self.text.is_some())
            .finish_non_exhaustive()
    }
}

impl<'a, 'b> MathLayout<'a, 'b> {
    /// A typesetter without a text callback.
    pub fn new(
        ast: &'a Ast,
        fonts: &'a MathFonts,
        store: &'a FontStore,
        params: &'a MathParams,
    ) -> Self {
        MathLayout {
            ast,
            fonts,
            store,
            params,
            text: None,
        }
    }

    /// Sets the callback that typesets `\text{..}` and friends. It gets the
    /// request and the font store and returns an hbox. Fonts it needs must
    /// already be in the store.
    #[must_use]
    pub fn with_text(
        mut self,
        f: &'b mut (dyn FnMut(&TextRequest<'_>, &FontStore) -> BoxNode + 'a),
    ) -> Self {
        self.text = Some(f);
        self
    }

    /// Builds the math list (noads) of `body` without typesetting it.
    pub fn mlist(&self, body: &[NodeId]) -> (MList, TagInfo, Vec<MathWarning>) {
        let mut b = build::Builder::new(self.ast, self.fonts, self.store, self.params);
        let l = b.list(body);
        (l, b.tag, b.warnings)
    }

    /// Typesets the math list `body` (e.g. the body of a `Math` node) in
    /// `style` (cramped if `cramped`) into an hlist, without penalties.
    pub fn formula(&mut self, body: &[NodeId], style: Style, cramped: bool) -> Formula {
        self.formula_with(body, style.code(cramped), false)
    }

    /// Inline math in a paragraph: `\mathon`, the formula with
    /// `\binoppenalty`/`\relpenalty` break penalties (TeX's
    /// `mlist_penalties`), `\mathoff`.
    pub fn inline(&mut self, body: &[NodeId]) -> Formula {
        let mut f = self.formula_with(body, StyleCode::T, true);
        let w = self.params.math_surround;
        let mut list = Vec::with_capacity(f.list.len() + 2);
        list.push(Node::Math(folio_layout::MathNode {
            width: w,
            after: false,
        }));
        list.append(&mut f.list);
        list.push(Node::Math(folio_layout::MathNode {
            width: w,
            after: true,
        }));
        f.list = list;
        f
    }

    /// Typesets an already built math list.
    pub fn typeset(&mut self, mlist: MList, style: StyleCode, penalties: bool) -> NodeList {
        let mut e = engine::Engine::new(
            self.fonts,
            self.store,
            self.params,
            self.text.as_deref_mut(),
        );
        e.mlist_to_hlist(mlist, style, penalties)
    }

    /// A display's formula (amsmath's `\if@display` is true).
    pub(crate) fn formula_with_display(&mut self, body: &[NodeId], style: StyleCode) -> Formula {
        let mut b = build::Builder::new(self.ast, self.fonts, self.store, self.params);
        b.display = true;
        let mlist = b.list(body);
        let (tag, mut warnings) = (b.tag, b.warnings);
        let mut e = engine::Engine::new(
            self.fonts,
            self.store,
            self.params,
            self.text.as_deref_mut(),
        );
        let list = e.mlist_to_hlist(mlist, style, false);
        warnings.append(&mut e.warnings);
        Formula {
            list,
            tag,
            warnings,
        }
    }

    pub(crate) fn formula_with(
        &mut self,
        body: &[NodeId],
        style: StyleCode,
        penalties: bool,
    ) -> Formula {
        let (mlist, tag, mut warnings) = self.mlist(body);
        let mut e = engine::Engine::new(
            self.fonts,
            self.store,
            self.params,
            self.text.as_deref_mut(),
        );
        let list = e.mlist_to_hlist(mlist, style, penalties);
        warnings.append(&mut e.warnings);
        Formula {
            list,
            tag,
            warnings,
        }
    }
}

/// Convenience: typesets `body` in `style` (see [`MathLayout::formula`]).
pub fn layout_formula(
    ast: &Ast,
    body: &[NodeId],
    style: Style,
    cramped: bool,
    fonts: &MathFonts,
    store: &FontStore,
    params: &MathParams,
) -> Formula {
    MathLayout::new(ast, fonts, store, params).formula(body, style, cramped)
}
