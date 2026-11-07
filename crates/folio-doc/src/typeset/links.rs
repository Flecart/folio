//! hyperref links (SPEC §8): `\ref`-like references and citations become links to
//! their anchors when hyperref is loaded, and `colorlinks` colours the link text.

use super::Engine;
use crate::color::ColorTable;
use folio_layout::{Color, ColorOp, LinkTarget, Node as LNode, Whatsit};

/// The start of a link target chosen after layout ([`Engine::ref_target`]): not a
/// character an anchor name has.
pub(crate) const LINK_DEST: &str = "\u{1}";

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

/// hyperref's destination names (SPEC §8): the anchor of each labelled counter is
/// named `<counter>.<value>` (`section.2`, `figure.1`, `equation.3`; footnotes
/// `Hfootnote.<n>`), so that `file.pdf#section.2` works. Other anchors keep folio's
/// names; a name already taken keeps the anchor's own name.
pub(crate) fn dest_names(doc: &crate::tree::Document) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    let mut taken = std::collections::HashSet::new();
    let mut labels: Vec<&crate::tree::LabelInfo> = doc.labels.values().collect();
    labels.sort_by(|a, b| a.target.cmp(&b.target));
    for l in labels {
        if l.target.is_empty() || l.counter.is_empty() || out.contains_key(&l.target) {
            continue;
        }
        let value: String = l.value.chars().filter(|c| !c.is_whitespace()).collect();
        if value.is_empty() {
            continue;
        }
        let name = match l.counter.as_str() {
            "footnote" => format!("Hfootnote.{value}"),
            c => format!("{c}.{value}"),
        };
        if taken.insert(name.clone()) {
            out.insert(l.target.clone(), name);
        }
    }
    // headings and captions without a label: from the contents lists
    for e in &doc.toc {
        if e.number.is_empty() || out.contains_key(&e.anchor) {
            continue;
        }
        let counter = match (e.list, e.level) {
            (crate::tree::ListOf::Figures, _) => "figure",
            (crate::tree::ListOf::Tables, _) => "table",
            (crate::tree::ListOf::Listings, _) => "lstlisting",
            (_, -1) => "part",
            (_, 0) => "chapter",
            (_, 1) => "section",
            (_, 2) => "subsection",
            (_, 3) => "subsubsection",
            (_, 4) => "paragraph",
            _ => "subparagraph",
        };
        let name = format!("{counter}.{}", e.number.trim());
        if taken.insert(name.clone()) {
            out.insert(e.anchor.clone(), name);
        }
    }
    out
}

impl Engine<'_> {
    /// The link target of `\ref{key}`: the anchor of the counter the label refers to,
    /// when the layout placed it, else the label itself. Which one changes no
    /// geometry, so it is chosen after layout, with the page values the fixpoint ends
    /// with ([`Laid::link_dests`](super::Laid::link_dests)): the target returned is a
    /// placeholder ([`LINK_DEST`] and a number) for the two. Without hyperref there is
    /// no link, and the label is returned.
    pub(crate) fn ref_target(&self, key: &str) -> String {
        match self.doc.labels.get(key) {
            Some(l) if !l.target.is_empty() && self.doc.settings.hyperref => {
                let mut d = self.link_dests.borrow_mut();
                d.push((l.target.clone(), format!("L:{key}")));
                format!("{LINK_DEST}{}", d.len() - 1)
            }
            _ => format!("L:{key}"),
        }
    }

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
        // the document's colours (a class defines its link colours without xcolor:
        // acmart's `ACMPurple`), else the base names
        s.colors
            .eval(spec)
            .ok()
            .or_else(|| ColorTable::base().eval(spec).ok())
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
