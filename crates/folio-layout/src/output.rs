//! Assembling finished pages: text block, footnotes, head and foot
//! (the effect of LaTeX's `\@makecol` and `\@outputpage`).

use crate::glue::Glue;
use crate::node::{BoxNode, Kern, KernKind, Node, NodeList, Rule};
use crate::pack::{hpack, vpack, PackParams, PackSpec};
use crate::page::{Page, FOOTINS, FOOTINS_B};
use crate::scaled::{Scaled, INF_BAD};

/// A page ready for the PDF writer: a media box and a vbox placed on it.
#[derive(Clone, Debug, PartialEq)]
pub struct PageBox {
    /// Media width.
    pub width: Scaled,
    /// Media height.
    pub height: Scaled,
    /// Distance from the left edge to the box's reference point.
    pub x: Scaled,
    /// Distance from the top edge to the box's top edge.
    pub y: Scaled,
    /// The page contents (a vbox).
    pub content: BoxNode,
}

/// Page geometry (LaTeX's `\paperwidth`, `\topmargin`, ...).
#[derive(Clone, Debug, PartialEq)]
pub struct PageLayout {
    /// `\paperwidth`.
    pub paper_width: Scaled,
    /// `\paperheight`.
    pub paper_height: Scaled,
    /// 1in + `\hoffset` + `\oddsidemargin`.
    pub left: Scaled,
    /// 1in + `\voffset` + `\topmargin`.
    pub top: Scaled,
    /// `\headheight`.
    pub head_height: Scaled,
    /// `\headsep`.
    pub head_sep: Scaled,
    /// `\textheight`.
    pub text_height: Scaled,
    /// `\textwidth`.
    pub text_width: Scaled,
    /// `\footskip`.
    pub foot_skip: Scaled,
    /// `\raggedbottom` (LaTeX's default for one-sided documents).
    pub ragged_bottom: bool,
    /// `\skip\footins`.
    pub footins_skip: Glue,
    /// The width of `\footnoterule` (`None`: LaTeX's 2in; zero: an empty rule, as
    /// `IEEEtran`'s).
    pub footnote_rule: Option<Scaled>,
}

impl PageLayout {
    /// LaTeX `article`, 10pt, letterpaper, one-sided.
    pub fn latex_article_10pt() -> PageLayout {
        let inch = Scaled::parse("1in").unwrap_or_default();
        PageLayout {
            paper_width: Scaled::parse("614.295pt").unwrap_or_default(),
            paper_height: Scaled::parse("794.96999pt").unwrap_or_default(),
            left: inch + Scaled::pt(62),
            top: inch + Scaled::pt(16),
            head_height: Scaled::pt(12),
            head_sep: Scaled::pt(25),
            text_height: Scaled::pt(550),
            text_width: Scaled::pt(345),
            foot_skip: Scaled::pt(30),
            ragged_bottom: true,
            footins_skip: Glue::new(Scaled::pt(9), Scaled::pt(4), Scaled::pt(2)),
            footnote_rule: None,
        }
    }
}

impl Default for PageLayout {
    fn default() -> Self {
        PageLayout::latex_article_10pt()
    }
}

fn quiet() -> PackParams {
    PackParams {
        badness: INF_BAD,
        fuzz: Scaled::MAX_DIMEN,
        overfull_rule: Scaled::ZERO,
    }
}

/// A class's `\footnoterule` of `width` (`\kern-3pt \hrule width w \kern2.6pt`);
/// nothing for a zero width.
pub fn footnote_rule_of(width: Option<Scaled>) -> NodeList {
    match width {
        None => footnote_rule(),
        Some(w) if w == Scaled::ZERO => Vec::new(),
        Some(w) => {
            let mut r = footnote_rule();
            if let Some(Node::Rule(rule)) = r.get_mut(1) {
                rule.width = Some(w);
            }
            r
        }
    }
}

/// LaTeX's `\footnoterule`: `\kern-3pt \hrule width 2in \kern2.6pt`.
pub fn footnote_rule() -> NodeList {
    vec![
        Node::Kern(Kern {
            width: Scaled::pt(-3),
            kind: KernKind::Explicit,
        }),
        Node::Rule(Rule {
            width: Scaled::parse("2in"),
            height: Some(Scaled::parse("0.4pt").unwrap_or_default()),
            depth: Some(Scaled::ZERO),
        }),
        Node::Kern(Kern {
            width: Scaled::parse("2.6pt").unwrap_or_default(),
            kind: KernKind::Explicit,
        }),
    ]
}

/// Composes a page like LaTeX's output routine: the text block (with
/// footnotes below a rule), the running head in a box of `\headheight`
/// and the foot at `\footskip` below the text block. `head`/`foot` are
/// horizontal lists set to `\textwidth`.
pub fn compose_page(page: Page, layout: &PageLayout, head: NodeList, foot: NodeList) -> PageBox {
    let Page {
        body, mut inserts, ..
    } = page;
    // keep: \@makecol: box255, then \skip\footins, \footnoterule, \unvbox\footins
    let mut col = body.list;
    let mut col_depth = body.depth;
    if let Some(fn_box) = inserts.remove(&FOOTINS) {
        col.push(Node::glue(layout.footins_skip));
        col.extend(footnote_rule_of(layout.footnote_rule));
        col_depth = fn_box.depth;
        col.extend(fn_box.list);
    }
    // keep: a second footnote class (manyfoot): each note brings its skip and rule
    if let Some(b) = inserts.remove(&FOOTINS_B) {
        col_depth = b.depth;
        col.extend(b.list);
    }
    // keep: \vbox to\@colht{\@texttop \unvbox\@outputbox \vskip-\dp \@textbottom}
    col.push(Node::Kern(Kern {
        width: -col_depth,
        kind: KernKind::Explicit,
    }));
    if layout.ragged_bottom {
        col.push(Node::glue(Glue {
            stretch: Scaled(7),
            ..Glue::fil()
        })); // keep: 0pt plus .0001fil
    }
    let text = vpack(
        col,
        PackSpec::Exactly(layout.text_height),
        Scaled::MAX_DIMEN,
        &quiet(),
    )
    .node;
    let head_line = hpack(head, PackSpec::Exactly(layout.text_width), &quiet()).node;
    let mut head_box = vpack(
        vec![Node::glue(Glue::fil()), head_line.into_hlist()],
        PackSpec::Exactly(layout.head_height),
        Scaled::MAX_DIMEN,
        &quiet(),
    )
    .node;
    head_box.depth = Scaled::ZERO;
    let foot_line = hpack(foot, PackSpec::Exactly(layout.text_width), &quiet()).node;
    // keep: \baselineskip\z@ \lineskip\z@: boxes touch, except the foot, which is
    // placed with \baselineskip = \footskip
    let foot_glue = layout.foot_skip - text.depth - foot_line.height;
    let inner = vec![
        head_box.into_vlist(),
        Node::glue(Glue::fixed(layout.head_sep)),
        text.into_vlist(),
        Node::glue(Glue::fixed(foot_glue)),
        foot_line.into_hlist(),
    ];
    let mut inner_box = vpack(inner, PackSpec::Natural, Scaled::MAX_DIMEN, &quiet()).node;
    inner_box.shift = layout.left - Scaled::parse("1in").unwrap_or_default();
    let top_margin = layout.top - Scaled::parse("1in").unwrap_or_default();
    let outer = vpack(
        vec![Node::glue(Glue::fixed(top_margin)), inner_box.into_vlist()],
        PackSpec::Natural,
        Scaled::MAX_DIMEN,
        &quiet(),
    )
    .node;
    let inch = Scaled::parse("1in").unwrap_or_default();
    PageBox {
        width: layout.paper_width,
        height: layout.paper_height,
        x: inch,
        y: inch,
        content: outer,
    }
}
