//! The beamer class (SPEC §5.10, ADR-0014): the doc-level data shared by the builder
//! (`build.rs`) and the typesetter (`typeset.rs`).
//!
//! - [`overlay`]: overlay specifications and the per-slide overlay state;
//! - [`style`]: beamer's colour and font model (`\setbeamercolor`, `\setbeamerfont`);
//! - [`themes`]: the theme files folio ships (beamer's template language, spliced at
//!   `\usetheme` like local packages) and the inner-theme choices.
//!
//! A frame becomes one [`Slide`] per overlay slide while the document is built; the
//! typesetter makes each slide one page.

pub mod overlay;
pub mod style;
pub mod themes;

mod build;

pub(crate) use build::{BeamerState, Wrapped};

use super::{Call, EnvCall, Load, Module};
use crate::build::Builder;
use crate::tree::{LengthExpr, Node};
use folio_layout::{Color, Scaled};

pub use overlay::Mode;

/// How covered material is shown (`\setbeamercovered`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cover {
    /// Not drawn, space kept (`invisible`, the default).
    #[default]
    Invisible,
    /// Drawn with its colours mixed with the background: `opacity` percent of the
    /// colour (`transparent` = 15).
    Transparent(u8),
}

/// beamer-specific tree nodes (one `Node::Beamer` variant in the document tree).
#[derive(Clone, Debug, PartialEq)]
pub enum BNode {
    /// One slide: one page (block).
    Slide(Box<Slide>),
    /// Covered material starts (`Some`) or ends (`None`) here (inline or block).
    Cover(Option<Cover>),
    /// `\tableofcontents` in a frame: built at layout from the navigation data.
    Toc(Toc),
    /// A `beamercolorbox` (inline box).
    ColorBox(Box<ColorBox>),
    /// An item mark of the inner theme (inline).
    Mark(Mark),
    /// Navigation material that needs the whole document (inline or block).
    Nav(Nav),
    /// `\nointerlineskip`: no interline glue before the next box (block).
    NoInterline,
}

/// The material of a navigation insert, made at layout (it needs every section and
/// frame of the document, as beamer reads them from the previous run's `.nav`).
#[derive(Clone, Debug, PartialEq)]
pub enum Nav {
    /// `\inserttotalframenumber`.
    TotalFrames,
    /// The continuation number of an `allowframebreaks` page (` I`, ` II`), empty on a
    /// frame that is not broken.
    Continuation,
    /// `\insertsectionnavigationhorizontal{w}{l}{r}`: the section names in a row.
    SectionsHorizontal {
        /// The width.
        width: LengthExpr,
        /// Material before (`\hskip0pt plus1filll`: right-aligned).
        fill_left: bool,
        /// Material after.
        fill_right: bool,
    },
    /// `\insertsubsectionnavigationhorizontal{w}{l}{r}`: the current section's
    /// subsections in a row.
    SubsectionsHorizontal {
        /// The width.
        width: LengthExpr,
        /// Material before.
        fill_left: bool,
        /// Material after.
        fill_right: bool,
    },
    /// `\insertsectionnavigation{w}`: the section names stacked, centred in `w`.
    Sections(LengthExpr),
    /// `\insertsubsectionnavigation{w}`: the current section's subsections stacked.
    Subsections(LengthExpr),
    /// `\insertnavigation{w}`: per section its name over one dot per frame (miniframes).
    MiniFrames(LengthExpr),
    /// `\insertverticalnavigation{w}`: sections with their subsections (sidebar).
    Vertical(LengthExpr),
}

/// An item mark (beamer's `itemize item` templates and the `enumerate` balls).
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    /// The shape.
    pub shape: Shape,
    /// The diameter or side (sp).
    pub size: Scaled,
    /// Raised above the baseline by (sp).
    pub raise: Scaled,
    /// Fill colour.
    pub color: Color,
    /// Text in the mark (enumerate balls, numbered TOC entries), white on the shape.
    pub text: Vec<Node>,
}

/// Item mark shapes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// A filled circle.
    Circle,
    /// A shaded sphere (drawn as a circle with a lighter highlight).
    Ball,
    /// A filled square.
    Square,
}

/// A `beamercolorbox`: a `\vbox` of width `wd` with beamer's padding keys, its
/// background painted when the colour has one.
#[derive(Clone, Debug, PartialEq)]
pub struct ColorBox {
    /// `wd` (default `\textwidth`).
    pub wd: Option<LengthExpr>,
    /// `ht`.
    pub ht: Option<LengthExpr>,
    /// `dp`.
    pub dp: Option<LengthExpr>,
    /// `sep`.
    pub sep: LengthExpr,
    /// `colsep*`/`colsep` (extra padding when the background is drawn).
    pub colsep: LengthExpr,
    /// `leftskip`, `rightskip` natural widths.
    pub skips: (LengthExpr, LengthExpr),
    /// Alignment: `l`, `c`, `r` (from the fill parts of the skips).
    pub align: char,
    /// Foreground.
    pub fg: Option<Color>,
    /// Background (`None`: transparent).
    pub bg: Option<Color>,
    /// A horizontal shading `bg` to this colour (folio's `shade` key; beamer's shadow
    /// theme frame title).
    pub shade: Option<Color>,
    /// Rounded corners at the top and at the bottom (`rounded=true`: both).
    pub round: [bool; 2],
    /// `shadow=true`.
    pub shadow: bool,
    /// The background reaches this far beyond both sides (beamer's rounded boxes: 4bp).
    pub ext: LengthExpr,
    /// Extra space inside the background above and below the material.
    pub pad: [LengthExpr; 2],
    /// The material starts with `\vbox{}`: its first baseline is `\baselineskip` down.
    pub vbox_top: bool,
    /// The content (vertical mode).
    pub body: Vec<Node>,
}

impl ColorBox {
    /// A box of beamer's defaults (`wd=\textwidth`, no padding, left aligned).
    pub fn new(body: Vec<Node>) -> ColorBox {
        let z = || LengthExpr("0pt".into());
        ColorBox {
            wd: None,
            ht: None,
            dp: None,
            sep: z(),
            colsep: z(),
            skips: (z(), z()),
            align: 'l',
            fg: None,
            bg: None,
            shade: None,
            round: [false; 2],
            shadow: false,
            ext: z(),
            pad: [z(), z()],
            vbox_top: false,
            body,
        }
    }
}

/// `\tableofcontents[options]`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Toc {
    /// The current section and subsection (indices into [`BeamerDoc::sections`]).
    pub current: (Option<usize>, Option<usize>),
    /// `currentsection`: other sections shaded.
    pub shade_other_sections: bool,
    /// `currentsubsection`: other subsections shaded.
    pub shade_other_subsections: bool,
    /// `hideallsubsections`.
    pub hide_all_subsections: bool,
    /// `hideothersubsections` (implied by `currentsection`).
    pub hide_other_subsections: bool,
    /// `sections={2-3}`: the sections shown (1-based, inclusive).
    pub sections: Option<(usize, usize)>,
    /// `firstsection=n`.
    pub first: Option<usize>,
    /// `pausesections`: the number of sections shown on this slide (the others are
    /// covered).
    pub reveal: Option<usize>,
}

/// One slide of a frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Slide {
    /// The frame number (`\insertframenumber`).
    pub frame: u32,
    /// The slide number within the frame (1-based).
    pub slide: u32,
    /// The frame title template's output (empty: no title).
    pub title: Vec<Node>,
    /// The body.
    pub body: Vec<Node>,
    /// The headline, footline and sidebars (templates built for this slide).
    pub head: Vec<Node>,
    /// See `head`.
    pub foot: Vec<Node>,
    /// The left sidebar.
    pub side_left: Vec<Node>,
    /// The right sidebar.
    pub side_right: Vec<Node>,
    /// The background (`\usebackgroundtemplate`, `background` template).
    pub background: Vec<Node>,
    /// Vertical placement: `t`, `c`, `b`.
    pub valign: char,
    /// `plain`: no headline, footline or sidebars.
    pub plain: bool,
    /// The palette index (colours of the canvas).
    pub canvas: Option<Color>,
    /// The anchor of the slide (frame start: `frame.N`).
    pub anchor: String,
    /// `shrink`: the body is scaled down to fit.
    pub shrink: bool,
    /// `allowframebreaks`: the body is split over as many pages as it needs, the frame
    /// title continued (`I`, `II`, ...).
    pub breaks: bool,
    /// The geometry (`\textwidth`, margins).
    pub geom: SlideGeom,
    /// The current section and subsection (indices into [`BeamerDoc::sections`]).
    pub nav: (Option<usize>, Option<usize>),
}

/// The text area of a slide (beamer's `\setbeamersize`, theme dependent).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SlideGeom {
    /// Left text margin (from the sidebar's edge).
    pub left: Scaled,
    /// Right text margin.
    pub right: Scaled,
    /// Left sidebar width.
    pub side_left: Scaled,
    /// Right sidebar width.
    pub side_right: Scaled,
}

/// A section in the navigation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavSection {
    /// The short title.
    pub title: Vec<Node>,
    /// The short title with its line breaks (`\\`), as the sidebar sets it.
    pub head: Vec<Node>,
    /// The section number (starred sections share the previous number).
    pub number: u32,
    /// Shown in `\tableofcontents` (not starred).
    pub in_toc: bool,
    /// Anchor of the first frame after it.
    pub anchor: String,
    /// The frame numbers in the section before its first subsection.
    pub frames: Vec<u32>,
    /// The subsections.
    pub subsections: Vec<NavSub>,
}

/// A subsection in the navigation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavSub {
    /// The short title.
    pub title: Vec<Node>,
    /// The short title with its line breaks (`\\`), as the sidebar sets it.
    pub head: Vec<Node>,
    /// The subsection number.
    pub number: u32,
    /// Shown in `\tableofcontents`.
    pub in_toc: bool,
    /// Anchor.
    pub anchor: String,
    /// The frame numbers in it.
    pub frames: Vec<u32>,
}

/// What the typesetter needs of a beamer document (`Settings::beamer`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BeamerDoc {
    /// `\paperwidth`, `\paperheight`.
    pub paper: (Scaled, Scaled),
    /// The mode.
    pub mode: Mode,
    /// Navigation data: sections in order.
    pub sections: Vec<NavSection>,
    /// The number of frames (`\inserttotalframenumber`).
    pub total_frames: u32,
    /// Colours the layout-time inserts use, resolved at `\begin{document}`:
    /// (`section in toc`, `subsection in toc`, `section in head/foot`, `subsection in
    /// head/foot`, `mini frame`, the item colour...) by name.
    pub colors: Vec<(String, Option<Color>, Option<Color>)>,
    /// Fonts of the same elements, as declarations.
    pub fonts: Vec<(String, Vec<crate::tree::FontDecl>)>,
    /// The TOC entry style of the inner theme.
    pub toc_style: themes::TocStyle,
    /// The navigation entries are compressed (`compress` outer theme option).
    pub compress: bool,
}

impl BeamerDoc {
    /// A resolved beamer colour (fg, bg).
    pub fn color(&self, name: &str) -> (Option<Color>, Option<Color>) {
        self.colors
            .iter()
            .find(|(n, _, _)| n == name)
            .map_or((None, None), |(_, f, b)| (*f, *b))
    }

    /// A resolved beamer font.
    pub fn font(&self, name: &str) -> &[crate::tree::FontDecl] {
        self.fonts
            .iter()
            .find(|(n, _)| n == name)
            .map_or(&[], |(_, f)| f.as_slice())
    }
}

/// beamer's paper size for `aspectratio=` (beamer.cls).
pub fn paper_size(aspect: &str) -> (Scaled, Scaled) {
    let cm = |s: &str| Scaled::parse(&format!("{s}cm")).unwrap_or_default();
    let (w, h) = match aspect {
        "2013" => ("14.00", "9.10"),
        "1610" => ("16.00", "10.00"),
        "169" => ("16.00", "9.00"),
        "149" => ("14.00", "9.00"),
        "54" => ("12.50", "10.00"),
        "32" => ("13.50", "9.00"),
        "141" => ("14.85", "10.50"),
        _ => ("12.80", "9.60"),
    };
    (cm(w), cm(h))
}

/// The module: the class and `beamerarticle`. Frames, overlays and themes are built in
/// `build.rs`; slides are composed by the layout hook `typeset.rs` (mounted in the
/// typesetter). Its commands are dispatched by a catch-all hook, as any command can
/// take an overlay specification; the hook declines outside beamer documents.
pub(crate) const MODULE: Module = Module {
    packages: &["beamer", "beamerarticle"],
    load: Some(load),
    any_command: Some(command),
    any_environment: Some(environment),
    ..Module::EMPTY
};

/// `\usepackage{beamerarticle}`: beamer's article mode (SPEC §5.10.6).
fn load(b: &mut Builder<'_>, l: &Load<'_>) {
    if l.name == "beamerarticle" && b.pkg.beamer.is_none() {
        b.beamer_class(l.options, true);
    }
}

fn command(b: &mut Builder<'_>, c: &Call<'_>, out: &mut Vec<Node>) -> bool {
    b.beamer_command(c.id, c.name, c.cmd, c.span, out)
}

fn environment(b: &mut Builder<'_>, e: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    b.beamer_environment(e.name, e.env, out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn s5_10_1_paper_sizes() {
        let (w, h) = paper_size("43");
        assert_eq!(
            (w, h),
            (
                Scaled::parse("12.8cm").unwrap(),
                Scaled::parse("9.6cm").unwrap()
            )
        );
        assert_eq!(paper_size("169").0, Scaled::parse("16cm").unwrap());
        assert_eq!(paper_size("1610").1, Scaled::parse("10cm").unwrap());
        assert_eq!(paper_size("54").0, Scaled::parse("12.5cm").unwrap());
    }
}
