//! Text dumps of boxes in the style of TeX's `\showbox` (§173–§198).
//!
//! Used by snapshot tests and for debugging. Glyphs are shown as
//! `\cmr10 a`; ligatures as `\cmr10 ^^[ (ligature ff)`.

use crate::font::FontStore;
use crate::glue::{GlueSet, GlueSign, Order};
use crate::node::{BoxNode, GlueKind, KernKind, Node};
use crate::scaled::Scaled;
use std::fmt::Write;

/// Dumps a box (as an hlist if `horizontal`).
pub fn dump_box(b: &BoxNode, horizontal: bool, fonts: &FontStore) -> String {
    let mut s = String::new();
    write_box(&mut s, b, horizontal, fonts, 0);
    s
}

/// Dumps a list of nodes, one per line, at depth 0.
pub fn dump_list(list: &[Node], fonts: &FontStore) -> String {
    let mut s = String::new();
    for n in list {
        write_node(&mut s, n, fonts, 0);
    }
    s
}

fn indent(s: &mut String, depth: usize) {
    for _ in 0..depth {
        s.push('.');
    }
}

fn char_repr(c: u16) -> String {
    match u8::try_from(c) {
        Ok(b) if (0x20..0x7f).contains(&b) => (b as char).to_string(),
        Ok(b) if b < 0x40 => format!("^^{}", (b + 0x40) as char),
        Ok(0x7f) => "^^?".to_string(),
        _ => format!("^^{c:02x}"),
    }
}

fn glue_set_repr(g: &GlueSet) -> Option<String> {
    if g.sign == GlueSign::Natural || g.num == 0 {
        return None;
    }
    // keep: TeX prints round(unity * glue_set) as a scaled value
    let v = Scaled(
        ((i128::from(g.num) * 65536 + i128::from(g.den) / 2) / i128::from(g.den.max(1))) as i32,
    );
    let sign = if g.sign == GlueSign::Shrinking {
        "- "
    } else {
        ""
    };
    let order = match g.order {
        Order::Normal => "",
        Order::Fil => "fil",
        Order::Fill => "fill",
        Order::Filll => "filll",
    };
    Some(format!("glue set {sign}{v}{order}"))
}

fn write_box(s: &mut String, b: &BoxNode, horizontal: bool, fonts: &FontStore, depth: usize) {
    indent(s, depth);
    let _ = write!(
        s,
        "\\{}box({}+{})x{}",
        if horizontal { 'h' } else { 'v' },
        b.height,
        b.depth,
        b.width
    );
    if let Some(g) = glue_set_repr(&b.glue_set) {
        let _ = write!(s, ", {g}");
    }
    if b.shift != Scaled::ZERO {
        let _ = write!(s, ", shifted {}", b.shift);
    }
    s.push('\n');
    for n in &b.list {
        write_node(s, n, fonts, depth + 1);
    }
}

fn font_name(fonts: &FontStore, id: crate::FontId) -> String {
    if usize::from(id.0) < fonts.len() {
        fonts.get(id).name.clone()
    } else {
        format!("FONT{}", id.0)
    }
}

#[allow(clippy::too_many_lines)] // keep: one arm per node kind, like TeX §183
fn write_node(s: &mut String, n: &Node, fonts: &FontStore, depth: usize) {
    match n {
        Node::HList(b) => write_box(s, b, true, fonts, depth),
        Node::VList(b) => write_box(s, b, false, fonts, depth),
        _ => {
            indent(s, depth);
            match n {
                Node::Glyph(g) => {
                    let _ = write!(s, "\\{} {}", font_name(fonts, g.font), char_repr(g.ch));
                }
                Node::Ligature(l) => {
                    let orig: String = l.orig.iter().map(|&c| char_repr(c)).collect();
                    let _ = write!(
                        s,
                        "\\{} {} (ligature {}{}{})",
                        font_name(fonts, l.glyph.font),
                        char_repr(l.glyph.ch),
                        if l.left_boundary { "|" } else { "" },
                        orig,
                        if l.right_boundary { "|" } else { "" }
                    );
                }
                Node::Rule(r) => {
                    let d =
                        |x: Option<Scaled>| x.map_or_else(|| "*".to_string(), |v| v.to_string());
                    let _ = write!(s, "\\rule({}+{})x{}", d(r.height), d(r.depth), d(r.width));
                }
                Node::Glue(g) => {
                    let name = match g.kind {
                        GlueKind::Normal | GlueKind::Space => "",
                        GlueKind::BaselineSkip => "(\\baselineskip)",
                        GlueKind::LineSkip => "(\\lineskip)",
                        GlueKind::ParSkip => "(\\parskip)",
                        GlueKind::LeftSkip => "(\\leftskip)",
                        GlueKind::RightSkip => "(\\rightskip)",
                        GlueKind::TopSkip => "(\\topskip)",
                        GlueKind::ParFillSkip => "(\\parfillskip)",
                        GlueKind::SplitTopSkip => "(\\splittopskip)",
                        GlueKind::ThinMuSkip => "(\\thinmuskip)",
                        GlueKind::MedMuSkip => "(\\medmuskip)",
                        GlueKind::ThickMuSkip => "(\\thickmuskip)",
                        GlueKind::AboveDisplaySkip => "(\\abovedisplayskip)",
                        GlueKind::BelowDisplaySkip => "(\\belowdisplayskip)",
                        GlueKind::AboveDisplayShortSkip => "(\\abovedisplayshortskip)",
                        GlueKind::BelowDisplayShortSkip => "(\\belowdisplayshortskip)",
                    };
                    let _ = write!(s, "\\glue{} {}", name, g.spec);
                }
                Node::Kern(k) => {
                    let _ = match k.kind {
                        KernKind::Font => write!(s, "\\kern{}", k.width),
                        KernKind::Explicit => write!(s, "\\kern {}", k.width),
                        KernKind::Accent => write!(s, "\\kern {} (for accent)", k.width),
                    };
                }
                Node::Penalty(p) => {
                    let _ = write!(s, "\\penalty {p}");
                }
                Node::Math(m) => {
                    let _ = write!(s, "\\math{}", if m.after { "off" } else { "on" });
                    if m.width != Scaled::ZERO {
                        let _ = write!(s, ", surrounded {}", m.width);
                    }
                }
                Node::Mark(m) => {
                    let _ = write!(s, "\\mark{{{}}}", m.text);
                }
                Node::Insert(i) => {
                    let _ = write!(
                        s,
                        "\\insert{}, natural size {}; split({},{}); float cost {}",
                        i.class, i.height, i.split_top_skip, i.depth, i.float_cost
                    );
                    s.push('\n');
                    for x in &i.list {
                        write_node(s, x, fonts, depth + 1);
                    }
                    return;
                }
                Node::Image(i) => {
                    let _ = write!(
                        s,
                        "\\image{}({}+{})x{}",
                        i.image, i.height, i.depth, i.width
                    );
                }
                Node::Whatsit(w) => {
                    let _ = write!(s, "\\whatsit {w:?}");
                }
                Node::Disc(d) => {
                    s.push_str("\\discretionary");
                    if !d.replace.is_empty() {
                        let _ = write!(s, " replacing {}", d.replace.len());
                    }
                    s.push('\n');
                    for x in &d.pre {
                        write_node(s, x, fonts, depth + 1);
                    }
                    for x in &d.post {
                        indent(s, depth + 1);
                        s.push('|');
                        let mut t = String::new();
                        write_node(&mut t, x, fonts, 0);
                        s.push_str(&t);
                    }
                    for x in &d.replace {
                        indent(s, depth + 1);
                        s.push('=');
                        let mut t = String::new();
                        write_node(&mut t, x, fonts, 0);
                        s.push_str(&t);
                    }
                    return;
                }
                Node::HList(_) | Node::VList(_) => unreachable!("handled above"),
            }
            s.push('\n');
        }
    }
}

/// The text of a line: characters (ligatures expanded through `map`) with
/// a space for each glue item. Used to compare line breaks with pdflatex.
pub fn line_text(b: &BoxNode, map: &dyn Fn(u16) -> String) -> String {
    let mut s = String::new();
    collect_text(&b.list, map, &mut s);
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn collect_text(list: &[Node], map: &dyn Fn(u16) -> String, s: &mut String) {
    for n in list {
        match n {
            Node::Glyph(g) => s.push_str(&map(g.ch)),
            Node::Ligature(l) => s.push_str(&map(l.glyph.ch)),
            Node::Glue(g) if g.spec.width != Scaled::ZERO || g.kind == GlueKind::Space => {
                s.push(' ');
            }
            Node::HList(b) | Node::VList(b) => collect_text(&b.list, map, s),
            Node::Disc(d) => collect_text(&d.replace, map, s),
            _ => {}
        }
    }
}
