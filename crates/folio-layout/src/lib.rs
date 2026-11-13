//! # folio-layout
//!
//! The layout stage of Folio (SPEC §6): a box-and-glue IR in fixed-point
//! arithmetic, TFM fonts, the text-to-hlist builder, `hpack`/`vpack`,
//! Knuth–Plass line breaking with Liang hyphenation, and the page builder.
//!
//! The algorithms are TeX's (TeX: The Program, parts 30–45), implemented on
//! Rust data structures (`Vec<Node>` lists, prefix sums instead of delta
//! nodes) with the same integer arithmetic, so the results agree with
//! pdflatex wherever the inputs agree (ADR-0001).
//!
//! ## Pipeline
//!
//! ```no_run
//! use folio_layout::*;
//! let kpse = KpseResolver::new("pdflatex");
//! let mut fonts = FontStore::new();
//! let cmr10 = fonts.load(&kpse, "cmr10", FontSize::Design).unwrap();
//! let hyph = Hyphenator::english(&kpse).unwrap();
//! let par = ParParams::latex_article_10pt();
//!
//! let mut b = HListBuilder::new(&fonts, cmr10, TextParams::default());
//! b.indent(Scaled::pt(15));
//! b.text("It is a truth universally acknowledged, that a single man ...");
//! let lines = break_paragraph(b.finish(), &par, &fonts, Some(&hyph));
//!
//! let mut v = VListBuilder::new();
//! v.append_paragraph(lines, &par);
//! let pages = build_pages(v.finish(), &PageParams::latex_article_10pt());
//! ```
//!
//! The PDF writer (`folio-pdf`) consumes [`PageBox`]es made by
//! [`compose_page`].

pub mod dump;
pub mod font;
pub mod glue;
pub mod hyph;
pub mod hyphenate;
mod ligkern;
pub mod linebreak;
pub mod microtype;
pub mod node;
pub mod output;
pub mod pack;
pub mod page;
pub mod scaled;
pub mod text;
pub mod tfm;
pub mod vf;

pub use font::{
    CharMetrics, FileKind, FileResolver, Font, FontId, FontStore, KpseResolver, LoadError,
};
pub use glue::{Glue, GlueSet, GlueSign, Order};
pub use hyph::Patterns;
pub use hyphenate::{Hyphenator, LcCodes};
pub use linebreak::{
    break_paragraph, break_paragraph_mt, BreakKind, Fitness, Line, MtParams, ParParams, Paragraph,
    VListBuilder,
};
pub use node::{
    BoxNode, Color, ColorOp, Disc, FillPath, GlueKind, GlueNode, Glyph, ImageId, ImageNode, Insert,
    Kern, KernKind, Ligature, LineCap, LineJoin, LinkTarget, Mark, MarkerId, MathNode, Node,
    NodeList, PathSeg, Rule, StrokePath, Whatsit,
};
pub use output::{compose_page, PageBox, PageLayout};
pub use pack::{hpack, vnatural, vpack, BoxProblem, PackParams, PackSpec, Packed};
pub use page::{
    build_pages, make_insert, Page, PageBuilder, PageMarks, PageParams, FOOTINS, FOOTINS_B,
};
pub use scaled::{badness, Scaled, Unit};
pub use text::{HListBuilder, SfCodes, TextParams};
pub use tfm::{FontSize, TfmError};
pub use vf::{VfOp, VirtualFont};

/// Whether the debugging variable `name` (a `FOLIO_DBG_*` name) is set. The
/// environment is read once per process: these flags are tested in inner loops (every
/// line of the page builder, every paragraph), where reading it each time showed up
/// in profiles.
pub fn debug_var(name: &str) -> bool {
    static SET: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    SET.get_or_init(|| {
        std::env::vars_os()
            .filter_map(|(k, _)| k.into_string().ok())
            .filter(|k| k.starts_with("FOLIO_DBG_"))
            .collect()
    })
    .iter()
    .any(|k| k == name)
}
