//! hyperref links (SPEC §8): `\ref`-like references and citations become links to
//! their anchors when hyperref is loaded, and `colorlinks` colours the link text.

use super::Engine;
use crate::color::ColorTable;
use folio_layout::{Color, ColorOp, LinkTarget, Node as LNode, Whatsit};

/// What a link points to (selects hyperref's colour).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LinkKind {
    /// `\ref`, `\cref`, `\hyperlink`, ... (`linkcolor`, red).
    Internal,
    /// `\cite` (`citecolor`, green).
    Cite,
    /// `\url`, `\href` (`urlcolor`, magenta).
    Url,
}

fn flag(v: Option<&String>) -> bool {
    v.is_some_and(|v| matches!(v.trim(), "" | "true"))
}

/// hyperref's options that decide how links look: `colorlinks` and `hidelinks` (or
/// `pdfborder={0 0 0}`) turn the borders off.
pub(crate) fn link_borders(settings: &crate::tree::Settings) -> bool {
    let i = &settings.pdf_info;
    settings.hyperref
        && !flag(i.get("colorlinks"))
        && !flag(i.get("hidelinks"))
        && i.get("pdfborder").is_none_or(|b| {
            b.split_whitespace()
                .any(|x| x.parse::<f64>().is_ok_and(|v| v != 0.0))
        })
}

impl Engine<'_> {
    /// The text colour of a link with `colorlinks`.
    fn link_color(&self, kind: LinkKind) -> Option<Color> {
        let s = &self.doc.settings;
        if !s.hyperref || !flag(s.pdf_info.get("colorlinks")) {
            return None;
        }
        let (key, default) = match kind {
            LinkKind::Internal => ("linkcolor", "red"),
            LinkKind::Cite => ("citecolor", "green"),
            LinkKind::Url => ("urlcolor", "magenta"),
        };
        let spec = s.pdf_info.get(key).map_or(default, String::as_str);
        let base;
        let table = if s.colors.loaded {
            &s.colors
        } else {
            base = ColorTable::new();
            &base
        };
        table.eval(spec).ok()
    }

    /// Starts a link to `target` (`#anchor` is a destination, anything else a URI),
    /// coloured with `colorlinks`.
    pub(crate) fn link_open(&mut self, target: &str, kind: LinkKind) {
        let target = match target.strip_prefix('#') {
            Some(d) => LinkTarget::Dest(d.to_string()),
            None => LinkTarget::Uri(target.to_string()),
        };
        self.push_node(LNode::Whatsit(Box::new(Whatsit::LinkStart { target })));
        if let Some(c) = self.link_color(kind) {
            self.push_node(super::color::op(ColorOp::Push(c)));
        }
    }

    /// Ends a link started by [`Engine::link_open`].
    pub(crate) fn link_close(&mut self, kind: LinkKind) {
        if self.link_color(kind).is_some() {
            self.push_node(super::color::op(ColorOp::Pop));
        }
        self.push_node(LNode::Whatsit(Box::new(Whatsit::LinkEnd)));
    }

    /// A reference or citation, linked to `anchor` when hyperref is loaded.
    pub(crate) fn linked(
        &mut self,
        anchor: Option<String>,
        kind: LinkKind,
        f: impl FnOnce(&mut Self),
    ) {
        let open = self.doc.settings.hyperref && anchor.is_some();
        if let Some(a) = anchor.filter(|_| open) {
            self.link_open(&format!("#{a}"), kind);
        }
        f(self);
        if open {
            self.link_close(kind);
        }
    }
}
