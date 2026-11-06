//! algorithm2e (SPEC §5.8): the body of its `algorithm` float as lines. The keywords
//! and blocks are folio's TeX (`algorithm2e.tex`, over the `\FolioAlg..` primitives of
//! `mod.rs`); this file splits the body into lines the way algorithm2e does: a
//! statement starts a numbered line wherever material follows a line end, `\;` ends it
//! (printing `;` unless `\DontPrintSemicolon`), and `\FolioAlgStop` (`\KwIn`..), `\tcp*` and
//! `\\` end one without the semicolon. Options read here: `linesnumbered`, `vlined`/
//! `noend` (no `end` lines), `ruled`/`algoruled` (the caption between rules, read by
//! `mod.rs::algorithm`). Not modelled: the vertical block rules of `lined`/`vlined`
//! (D-060), `\SetKw..` definers whose name is built with `\csname`.

use super::{emit, Emit, Line, Start};
use crate::build::Builder;
use crate::tree::{Family, FontDecl, LengthExpr, Node, Size};
use folio_syntax::ast::{Arg, ArgValue, NodeKind};
use folio_syntax::NodeId;

/// The package's options and the settings its commands changed.
#[derive(Debug, Default)]
pub(crate) struct Alg2eState {
    /// `\DontPrintSemicolon` (`true`) / `\PrintSemicolon`.
    pub(crate) no_semicolon: bool,
    /// `\LinesNumbered` / `\LinesNotNumbered` after the options.
    pub(crate) numbered: Option<bool>,
    /// `\SetAlgoNoEnd`, `\SetAlgoVlined` (`true`) / `\SetAlgoLined`, `\SetAlgoNoLine`.
    pub(crate) no_end: Option<bool>,
}

/// A setting command, in the preamble or an algorithm (`true`: it was one).
pub(super) fn setting(b: &mut Builder<'_>, name: &str) -> bool {
    let s = &mut b.pkg.alg.a2e;
    match name {
        "DontPrintSemicolon" => s.no_semicolon = true,
        "PrintSemicolon" => s.no_semicolon = false,
        "LinesNumbered" | "LinesNumberedHidden" => s.numbered = Some(true),
        "LinesNotNumbered" => s.numbered = Some(false),
        "SetAlgoNoEnd" | "SetAlgoVlined" => s.no_end = Some(true),
        "SetAlgoLined" | "SetAlgoNoLine" => s.no_end = Some(false),
        _ => return false,
    }
    true
}

/// `\tcp{text}` (`// text`) and `\tcc{text}` (`/* text */`) in `\CommentSty`
/// (typewriter).
pub(super) fn comment(b: &mut Builder<'_>, name: &str, arg: Option<&Arg>) -> Vec<Node> {
    let (open, close) = if name == "tcc" {
        ("/* ", " */")
    } else {
        ("// ", "")
    };
    let mut g = vec![
        Node::Font(FontDecl::Family(Family::Mono)),
        Node::Text(open.into()),
    ];
    g.extend(b.conv_arg(arg));
    if !close.is_empty() {
        g.push(Node::Text(close.into()));
    }
    vec![Node::Group(g)]
}

fn has_option(b: &Builder<'_>, o: &str) -> bool {
    b.settings
        .packages
        .get("algorithm2e")
        .is_some_and(|v| v.iter().any(|x| x.trim() == o))
}

/// Converts an algorithm2e `algorithm` body (`ids`) into `out`: the caption and labels
/// outside lines as they are, then the lines as one list.
pub(super) fn body(b: &mut Builder<'_>, ids: &[NodeId], out: &mut Vec<Node>) {
    let saved = (
        b.pkg.alg.a2e.no_semicolon,
        b.pkg.alg.a2e.numbered,
        b.pkg.alg.a2e.no_end,
    );
    let mut w = Walk {
        lines: Vec::new(),
        depth: 0,
        open: false,
        number: 0,
        run: Vec::new(),
    };
    let saved_label = b.cur.clone();
    w.walk(b, ids, out);
    w.flush(b);
    b.cur = saved_label;
    let st = &b.pkg.alg.a2e;
    let numbered = st
        .numbered
        .unwrap_or_else(|| has_option(b, "linesnumbered") || has_option(b, "linesnumberedhidden"));
    let style = Emit {
        freq: u32::from(numbered),
        size: Size::Footnote,
        delim: String::new(),
        bold: true,
        indent: "1em".into(),
        first_line: false,
        left_margin: "\\parindent",
        label_sep: "0.7em",
    };
    let lines = std::mem::take(&mut w.lines);
    out.push(Node::ParBreak);
    out.push(Node::Group(vec![emit(b, lines, &style)]));
    let a = &mut b.pkg.alg.a2e;
    (a.no_semicolon, a.numbered, a.no_end) = saved;
}

/// The line splitter's state.
struct Walk {
    lines: Vec<Line>,
    depth: usize,
    /// A line takes material (else material starts a new numbered line).
    open: bool,
    number: u32,
    /// Material of the open line, not yet converted.
    run: Vec<NodeId>,
}

impl Walk {
    fn flush(&mut self, b: &mut Builder<'_>) {
        if self.run.is_empty() {
            return;
        }
        let run = std::mem::take(&mut self.run);
        if let Some(l) = self.lines.last_mut() {
            b.list(&run, &mut l.body);
        }
    }

    fn new_line(&mut self, b: &mut Builder<'_>, start: Start) {
        self.flush(b);
        let number = if matches!(start, Start::Line) {
            self.number += 1;
            b.set_current_label(self.number.to_string(), "AlgoLine");
            Some(self.number)
        } else {
            None
        };
        self.lines.push(Line {
            depth: self.depth,
            start,
            number,
            body: Vec::new(),
        });
        self.open = true;
    }

    fn end_line(&mut self, b: &mut Builder<'_>, semicolon: bool) {
        self.flush(b);
        if semicolon && self.open && !b.pkg.alg.a2e.no_semicolon {
            if let Some(l) = self.lines.last_mut() {
                l.body.push(Node::Text(";".into()));
            }
        }
        self.open = false;
    }

    fn walk(&mut self, b: &mut Builder<'_>, ids: &[NodeId], out: &mut Vec<Node>) {
        for &id in ids {
            let ast = b.ast;
            let kind = ast.kind(id);
            let cmd = match kind {
                NodeKind::Command(c) => Some((ast.str(c.name), c)),
                _ => None,
            };
            let blank = matches!(
                kind,
                NodeKind::Space | NodeKind::ParBreak | NodeKind::Comment(_)
            );
            match cmd {
                Some(("FolioAlgLine", _)) => self.new_line(b, Start::Line),
                Some(("FolioAlgItem", c)) => {
                    self.flush(b);
                    // `Input:` starts the line's text (at the algorithm's margin)
                    let label = b.conv_arg(c.args.first());
                    self.new_line(b, Start::Item(Vec::new()));
                    if let Some(l) = self.lines.last_mut() {
                        l.body.extend(label);
                        l.body.push(Node::Space);
                    }
                }
                Some(("FolioAlgEnd", c)) => {
                    self.end_line(b, false);
                    let no_end = b
                        .pkg
                        .alg
                        .a2e
                        .no_end
                        .unwrap_or_else(|| has_option(b, "vlined") || has_option(b, "noend"));
                    if !no_end {
                        self.new_line(b, Start::Line);
                        let t = b.conv_arg(c.args.first());
                        if let Some(l) = self.lines.last_mut() {
                            l.body.extend(t);
                        }
                    }
                    self.open = false;
                }
                Some(("FolioAlgOpen", _)) => {
                    self.end_line(b, false);
                    self.depth += 1;
                }
                Some(("FolioAlgClose", _)) => {
                    self.end_line(b, false);
                    self.depth = self.depth.saturating_sub(1);
                }
                Some(("FolioAlgStop" | "\\", _)) => self.end_line(b, false),
                Some((";", _)) => self.end_line(b, true),
                Some((n @ ("tcp" | "tcc"), c))
                    if matches!(c.args.first().map(|a| &a.value), Some(ArgValue::Bool(true))) =>
                {
                    // `\tcp*`: `;`, the comment flush right, the end of the line
                    if !self.open {
                        self.new_line(b, Start::Line);
                    }
                    self.flush(b);
                    let text = comment(b, n, c.args.get(2));
                    let semi = !b.pkg.alg.a2e.no_semicolon;
                    if let Some(l) = self.lines.last_mut() {
                        if semi {
                            l.body.push(Node::Text(";".into()));
                        }
                        l.body.push(Node::HFill(2));
                        l.body.extend(text);
                    }
                    self.open = false;
                }
                Some(("FolioAlgBlank", _)) => {
                    // `\BlankLine`: `\vskip 1ex` after the line
                    self.end_line(b, false);
                    if let Some(l) = self.lines.last_mut() {
                        l.body.push(Node::VSkip {
                            len: LengthExpr("1ex".into()),
                            add: false,
                        });
                    }
                }
                Some((n, _)) if setting(b, n) => {}
                Some(("label", _)) if !self.open && !self.lines.is_empty() => {
                    // `..\;\label{l}`: the line just ended
                    self.flush(b);
                    if let Some(l) = self.lines.last_mut() {
                        b.list(&[id], &mut l.body);
                    }
                }
                Some(("caption" | "label", _)) if !self.open => {
                    // the float's own caption and label: outside the lines
                    self.flush(b);
                    b.list(&[id], out);
                }
                _ if blank && !self.open => {}
                _ => {
                    if !self.open {
                        self.new_line(b, Start::Line);
                    }
                    self.run.push(id);
                }
            }
        }
    }
}
