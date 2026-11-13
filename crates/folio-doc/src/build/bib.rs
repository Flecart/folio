//! Builder cases for bibliographies (SPEC §7.1): the cite keys, `\bibliographystyle`
//! and `\bibliography` that the bibliography stage needs, and the `thebibliography`
//! environment of a `.bbl` (with natbib's `Short(Year)Long` labels).

use super::Builder;
use crate::keyval::Piece;
use crate::tree::{BibItem, BibLabel, Node};
use folio_syntax::ast::{ArgShape, ArgValue, Command, Environment};
use folio_syntax::{NodeId, NodeKind};

/// The citation commands whose braced arguments are cite keys.
pub(crate) fn is_cite_command(name: &str) -> bool {
    matches!(
        name,
        "cite"
            | "citep"
            | "citet"
            | "citeauthor"
            | "citeyear"
            | "citeyearpar"
            | "citealt"
            | "citealp"
            | "citenum"
            | "citen"
            | "citeonline"
            | "Citet"
            | "Citep"
            | "Citealt"
            | "Citealp"
            | "Citeauthor"
            | "textcite"
            | "parencite"
            | "autocite"
            | "fullcite"
            | "nocite"
    )
}

impl Builder<'_> {
    /// Records the keys of a citation command in source order (`\citation`); not those
    /// in the `.bbl` text, which the bibliography is computed without (SPEC §7.1).
    pub(crate) fn record_cites(&mut self, c: &Command) {
        if self.in_bbl {
            return;
        }
        for arg in &c.args {
            if arg.shape == ArgShape::Brace {
                if let Some(t) = self.arg_text(Some(arg)) {
                    for k in t.split(',').map(str::trim).filter(|k| !k.is_empty()) {
                        self.settings.bib.cites.push(k.to_string());
                    }
                }
            }
        }
    }

    /// `\bibliographystyle`, `\bibliography`; `true` if handled.
    pub(crate) fn bib_command(
        &mut self,
        id: NodeId,
        name: &str,
        c: &Command,
        out: &mut Vec<Node>,
    ) -> bool {
        match name {
            "bibliographystyle" => {
                let st = self.arg_text(c.args.first());
                if self.settings.bib.style.is_none() {
                    self.settings.bib.style.clone_from(&st);
                }
                self.settings.bib.punct_style = st;
            }
            "bibliography" => {
                let files = self.arg_text(c.args.first()).unwrap_or_default();
                self.settings.bib.files = files
                    .split(',')
                    .map(|f| f.trim().to_string())
                    .filter(|f| !f.is_empty())
                    .collect();
                let sp = self.ast.span(id);
                self.settings.bib.span = Some((sp.start, sp.end));
                // a `\bibliography` whose `.bbl` follows it (speculation) adds nothing
                if self.opts.bbl_after != self.settings.bib.span {
                    out.push(Node::Bibliography(Vec::new()));
                }
            }
            // the spliced `.bbl` text (SPEC §7.1)
            "FolioRegion" | "FolioEndRegion"
                if self.arg_text(c.args.first()).as_deref() == Some("bbl") =>
            {
                self.in_bbl = name == "FolioRegion";
            }
            // biblatex (SPEC §7.1, D-211): the first `\printbibliography` is where the
            // entries of the document's `.bbl` go; the others print nothing
            "printbibliography" if self.settings.packages.contains_key("biblatex") => {
                if self.settings.bib.span.is_none() {
                    let sp = self.ast.span(id);
                    self.settings.bib.span = Some((sp.start, sp.end));
                    self.settings.bib.biblatex = true;
                    out.push(Node::Bibliography(Vec::new()));
                }
            }
            _ => return false,
        }
        true
    }

    /// `thebibliography`: items split at `\bibitem`, labels recorded (SPEC §7.1).
    pub(crate) fn thebibliography(&mut self, e: &Environment, out: &mut Vec<Node>) {
        let mut items: Vec<BibItem> = Vec::new();
        let mut cur: Option<(String, Vec<NodeId>)> = None;
        let mut n = 0usize;
        let mut author_year = true;
        let mut any = false;
        let body: Vec<NodeId> = e.body.clone();
        if let Some(ArgValue::Nodes(ids)) = e.args.first().map(|a| &a.value) {
            let ids = ids.clone();
            let mut w = Vec::new();
            self.list(&ids, &mut w);
            self.settings.bib.widest = Some(w).filter(|w| !w.is_empty());
        }
        let flush = |b: &mut Self, cur: Option<(String, Vec<NodeId>)>, items: &mut Vec<BibItem>| {
            if let Some((key, ids)) = cur {
                let mut text = Vec::new();
                b.list(&ids, &mut text);
                while matches!(text.first(), Some(Node::Space | Node::ParBreak)) {
                    text.remove(0);
                }
                while matches!(text.last(), Some(Node::Space | Node::ParBreak)) {
                    text.pop();
                }
                let label = b
                    .settings
                    .bib
                    .labels
                    .get(&key)
                    .map(|l| crate::tree::plain_text(&l.num))
                    .unwrap_or_default();
                items.push(BibItem { label, key, text });
            }
        };
        for id in body {
            if let NodeKind::Command(c) = self.ast.kind(id) {
                if self.s(c.name) == "bibitem" {
                    let c = (**c).clone();
                    flush(self, cur.take(), &mut items);
                    n += 1;
                    any = true;
                    let key = self.arg_text(c.args.get(1)).unwrap_or_default();
                    let mut label = BibLabel {
                        num: vec![Node::Text(n.to_string())],
                        ..BibLabel::default()
                    };
                    match c.args.first().map(|a| &a.value) {
                        Some(ArgValue::Nodes(ids)) => {
                            let ids = ids.clone();
                            let mut pieces = Vec::new();
                            self.label_pieces(&ids, &mut pieces);
                            if let Some((short, year, long)) = split_natbib(pieces.clone()) {
                                label.short = self.kv_nodes(&short);
                                label.year = self.kv_nodes(&year);
                                label.long = long.map(|l| self.kv_nodes(&l));
                            } else {
                                author_year = false;
                                label.num = self.kv_nodes(&pieces);
                            }
                        }
                        _ => author_year = false,
                    }
                    self.settings.bib.labels.insert(key.clone(), label);
                    cur = Some((key, Vec::new()));
                    continue;
                }
            }
            if let Some((_, ids)) = cur.as_mut() {
                ids.push(id);
            }
        }
        flush(self, cur.take(), &mut items);
        self.settings.bib.author_year = any && author_year;
        out.push(Node::Bibliography(items));
    }

    /// Like `kv_pieces`, but braces are dropped (`{-}` in `Coda{-}Forno`).
    fn label_pieces(&self, ids: &[NodeId], out: &mut Vec<Piece<NodeId>>) {
        for &id in ids {
            match self.ast.kind(id) {
                NodeKind::Text(t) => out.push(Piece::Text(self.s(*t).to_string())),
                NodeKind::Space | NodeKind::ParBreak => out.push(Piece::Text(" ".into())),
                NodeKind::Comment(_) => {}
                NodeKind::Tilde => out.push(Piece::Text("~".into())),
                NodeKind::Group(g) => {
                    let g = g.clone();
                    self.label_pieces(&g, out);
                }
                _ => out.push(Piece::Opaque(id)),
            }
        }
    }
}

type Pieces = Vec<Piece<NodeId>>;

/// Splits a natbib label `Short(Year)Long` at its first `(` and the matching `)`.
fn split_natbib(pieces: Pieces) -> Option<(Pieces, Pieces, Option<Pieces>)> {
    let mut short = Vec::new();
    let mut year = Vec::new();
    let mut long = Vec::new();
    let mut state = 0; // 0 short, 1 year, 2 long
    for p in pieces {
        match p {
            Piece::Opaque(o) => match state {
                0 => short.push(Piece::Opaque(o)),
                1 => year.push(Piece::Opaque(o)),
                _ => long.push(Piece::Opaque(o)),
            },
            Piece::Text(t) => {
                let mut buf = String::new();
                for ch in t.chars() {
                    match (state, ch) {
                        (0, '(') => {
                            short.push(Piece::Text(std::mem::take(&mut buf)));
                            state = 1;
                        }
                        (1, ')') => {
                            year.push(Piece::Text(std::mem::take(&mut buf)));
                            state = 2;
                        }
                        _ => buf.push(ch),
                    }
                }
                if !buf.is_empty() {
                    match state {
                        0 => short.push(Piece::Text(buf)),
                        1 => year.push(Piece::Text(buf)),
                        _ => long.push(Piece::Text(buf)),
                    }
                }
            }
        }
    }
    if state != 2 {
        return None;
    }
    let long = (!long.is_empty()).then_some(long);
    Some((short, year, long))
}
