//! Shared helpers for folio-math's tests: font loading, a text callback,
//! and typesetting a formula from LaTeX source.
#![allow(dead_code)]

use folio_layout::{
    hpack, BoxNode, FontSize, FontStore, HListBuilder, KpseResolver, Node, PackParams, PackSpec,
    TextParams,
};
use folio_math::{font_for, Fam, MathConfig, MathFonts, MathLayout, MathParams, Style};
use folio_syntax::{Ast, NodeKind};

/// Fonts and parameters for one class size.
pub struct Env {
    pub kpse: KpseResolver,
    pub store: FontStore,
    pub fonts: MathFonts,
    pub params: MathParams,
}

/// Loads the math fonts for a `size`-pt class (amsmath + amssymb), or
/// `None` if the TFM files are not installed (the test is then skipped).
pub fn env(size: u8) -> Option<Env> {
    let kpse = KpseResolver::new("pdflatex");
    let mut store = FontStore::new();
    let cfg = MathConfig {
        text_size: MathConfig::class_size(size),
        amsmath: true,
        amssymb: true,
        setup: None,
    };
    let fonts = MathFonts::load(&kpse, &mut store, cfg).ok()?;
    // text fonts the callback may use
    for &s in &fonts.sizes {
        for fam in [Fam::RM, Fam::BF] {
            let (name, at) = font_for(fam, s, true);
            let _ = store.load(&kpse, name, FontSize::At(at));
        }
    }
    Some(Env {
        kpse,
        store,
        fonts,
        params: MathParams::latex(size),
    })
}

/// Like [`env`], with a math font package's setup (`newtx`, `acmart`, ...)
/// for a `size`-pt class (acmart: 9pt).
pub fn env_setup(setup: &str, size: u8) -> Option<Env> {
    let kpse = KpseResolver::new("pdflatex");
    let mut store = FontStore::new();
    let cfg = MathConfig {
        text_size: if size == 9 {
            folio_layout::Scaled::pt(9)
        } else {
            MathConfig::class_size(size)
        },
        amsmath: true,
        amssymb: true,
        setup: Some(folio_math::setup::by_name(setup)?),
    };
    let fonts = MathFonts::load(&kpse, &mut store, cfg).ok()?;
    for &s in &fonts.sizes {
        for fam in [Fam::RM, Fam::BF] {
            let (name, at) = font_for(fam, s, true);
            let _ = store.load(&kpse, name, FontSize::At(at));
        }
    }
    let class = if size == 9 { 10 } else { size };
    let mut params = MathParams::latex(class).with_setup(cfg.setup);
    if size == 9 {
        // acmart sigconf: \baselineskip 11pt, \jot 2.75pt
        let bs = folio_layout::Scaled::pt(11);
        params.baseline_skip = folio_layout::Glue::fixed(bs);
        params.strut_height = bs.xn_over_d(folio_layout::scaled::round_decimals("7"), 65536);
        params.strut_depth = bs.xn_over_d(folio_layout::scaled::round_decimals("3"), 65536);
        params.jot = folio_layout::Scaled::from_decimal(2, "75");
    }
    Some(Env {
        kpse,
        store,
        fonts,
        params,
    })
}

/// Parses `src` (math material, without `$`) as `$src$` with amsmath and
/// amssymb loaded. Returns the AST and the formula's body.
pub fn parse_math(src: &str) -> (Ast, Vec<folio_syntax::NodeId>) {
    let doc = format!("\\usepackage{{amsmath,amssymb}}${src}$");
    let (_sm, ast, _d) = folio_syntax::parse_str(&doc);
    let body = ast
        .root_children()
        .iter()
        .find_map(|&n| match ast.kind(n) {
            NodeKind::Math(m) => Some(m.body.clone()),
            _ => None,
        })
        .unwrap_or_default();
    (ast, body)
}

/// A minimal text callback: `Text` and `Space` nodes in cmr (or cmbx for
/// `\textbf`) at the requested size; nested `$..$` is typeset in the
/// request's style (amstext's `\everymath`).
pub fn text_box_env(env: &Env, ast: &Ast, req: &folio_math::TextRequest<'_>) -> BoxNode {
    text_box_inner(ast, req.nodes, req.size, &env.store, Some((env, req.style)))
}

/// [`text_box_env`] without nested math.
pub fn text_box(
    ast: &Ast,
    nodes: &[folio_syntax::NodeId],
    size: folio_layout::Scaled,
    store: &FontStore,
) -> BoxNode {
    text_box_inner(ast, nodes, size, store, None)
}

fn text_box_inner(
    ast: &Ast,
    nodes: &[folio_syntax::NodeId],
    size: folio_layout::Scaled,
    store: &FontStore,
    math: Option<(&Env, Style)>,
) -> BoxNode {
    let mut fam = Fam::RM;
    let mut ids: Vec<folio_syntax::NodeId> = nodes.to_vec();
    if let [one] = nodes {
        if let NodeKind::Command(c) = ast.kind(*one) {
            if ast.str(c.name) == "textbf" {
                fam = Fam::BF;
            }
            ids = c
                .args
                .iter()
                .find_map(|a| a.nodes())
                .map(<[_]>::to_vec)
                .unwrap_or_default();
        }
    }
    let (name, at) = font_for(fam, size, true);
    let font = store
        .iter()
        .find(|(_, f)| f.name == name && f.size == at)
        .map(|(id, _)| id)
        .unwrap_or_default();
    let mut b = HListBuilder::new(
        store,
        font,
        TextParams {
            hyphen_discs: false,
            ..TextParams::default()
        },
    );
    for id in ids {
        match ast.kind(id) {
            NodeKind::Text(t) => b.text(ast.str(*t)),
            NodeKind::Space => b.space(),
            NodeKind::Math(m) => {
                if let Some((env, style)) = math {
                    let mut ml = MathLayout::new(ast, &env.fonts, &env.store, &env.params);
                    let f = ml.formula(&m.body, style, false);
                    b.push(Node::Math(folio_layout::MathNode {
                        width: folio_layout::Scaled::ZERO,
                        after: false,
                    }));
                    for n in f.list {
                        b.push(n);
                    }
                    b.push(Node::Math(folio_layout::MathNode {
                        width: folio_layout::Scaled::ZERO,
                        after: true,
                    }));
                }
            }
            _ => {}
        }
    }
    hpack(b.finish(), PackSpec::Natural, &PackParams::default()).node
}

/// Typesets `src` like `\hbox{$src$}` (`\displaystyle` first if `display`).
pub fn typeset(env: &Env, src: &str, display: bool) -> BoxNode {
    let (ast, body) = parse_math(src);
    let mut cb =
        |req: &folio_math::TextRequest<'_>, _store: &FontStore| text_box_env(env, &ast, req);
    let mut ml = MathLayout::new(&ast, &env.fonts, &env.store, &env.params).with_text(&mut cb);
    let style = if display { Style::Display } else { Style::Text };
    let f = ml.formula(&body, style, false);
    let mut list = vec![Node::Math(folio_layout::MathNode {
        width: folio_layout::Scaled::ZERO,
        after: false,
    })];
    list.extend(f.list);
    list.push(Node::Math(folio_layout::MathNode {
        width: folio_layout::Scaled::ZERO,
        after: true,
    }));
    hpack(list, PackSpec::Natural, &PackParams::default()).node
}
