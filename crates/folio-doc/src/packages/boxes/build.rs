//! Builder cases for the box, float and table packages of P5e (SPEC §5.8): tcolorbox
//! (`\newtcolorbox`, `\tcbset`, the `tcolorbox` environment), adjustbox, wrapfig,
//! subfigure, algorithm, comment, nicefrac and tikz pictures.

use crate::build::Builder;
use crate::keyval::{self, Item, Piece};
use crate::tree::{BoxKind, FloatKind, LengthExpr, Node, TcBox, WrapFloat};
use folio_syntax::ast::{ArgValue, Command, Environment};
use folio_syntax::{NodeId, NodeKind};
use std::collections::BTreeMap;

/// A `\newtcolorbox` definition.
#[derive(Clone, Debug, Default)]
pub(crate) struct TcbDef {
    /// The options template (with `#n` parameters as text).
    template: Vec<NodeId>,
    /// `[init options]` of `\newtcolorbox`.
    init: Vec<NodeId>,
    /// The default of the optional first argument.
    default: Option<Vec<NodeId>>,
}

/// A tcolorbox being built: the box so far, its `fonttitle` and `subtitle style`.
type TcbParent = (TcBox, Vec<Piece<NodeId>>, Vec<Piece<NodeId>>);

/// Package state kept by the builder.
#[derive(Clone, Debug, Default)]
pub(crate) struct BoxState {
    pub(crate) tcb: BTreeMap<String, TcbDef>,
    /// `\tcbset{..}` options, applied before each box's own.
    tcbset: Vec<Piece<NodeId>>,
    /// pgfkeys styles (`name/.style={..}`, `.append style`), by name.
    tcb_styles: BTreeMap<String, Vec<Piece<NodeId>>>,
    /// Depth of `subfigure`/`subtable` environments (their captions are sub-captions).
    pub(crate) in_sub: u32,
    /// The current float's own `\caption` has been numbered.
    pub(crate) main_caption: bool,
    /// `\begin{document}` has been seen.
    pub(crate) in_body: bool,
    /// The tcolorboxes being built, innermost last: what `\tcbsubtitle` takes from its
    /// box (the box so far, `fonttitle` and `subtitle style`).
    parents: Vec<TcbParent>,
}

impl Builder<'_> {
    /// Splits AST nodes into keyval pieces: text is scanned, groups are flattened
    /// with their braces, comments dropped, anything else is opaque.
    pub(crate) fn kv_pieces(&self, ids: &[NodeId], out: &mut Vec<Piece<NodeId>>) {
        for &id in ids {
            match self.ast.kind(id) {
                NodeKind::Text(t) => out.push(Piece::Text(self.s(*t).to_string())),
                NodeKind::Space | NodeKind::ParBreak => out.push(Piece::Text(" ".into())),
                NodeKind::Comment(_) => {}
                NodeKind::Tilde => out.push(Piece::Text("~".into())),
                NodeKind::Group(g) => {
                    out.push(Piece::Text("{".into()));
                    let g = g.clone();
                    self.kv_pieces(&g, out);
                    out.push(Piece::Text("}".into()));
                }
                _ => out.push(Piece::Opaque(id)),
            }
        }
    }

    pub(crate) fn arg_pieces(&self, a: Option<&folio_syntax::ast::Arg>) -> Vec<Piece<NodeId>> {
        let mut v = Vec::new();
        if let Some(ArgValue::Nodes(n)) = a.map(|a| &a.value) {
            self.kv_pieces(n, &mut v);
        }
        v
    }

    /// The text of a value (opaque pieces printed as source).
    pub(crate) fn kv_text(&self, v: &[Piece<NodeId>]) -> String {
        let mut s = String::new();
        for p in v {
            match p {
                Piece::Text(t) => s.push_str(t),
                Piece::Opaque(id) => s.push_str(&self.src(&[*id])),
            }
        }
        s.trim().to_string()
    }

    /// A value as document nodes (braces in text are dropped).
    pub(crate) fn kv_nodes(&mut self, v: &[Piece<NodeId>]) -> Vec<Node> {
        let mut out = Vec::new();
        for p in v {
            match p {
                Piece::Text(t) => {
                    let mut buf = String::new();
                    for c in t.chars() {
                        match c {
                            '{' | '}' => {}
                            ' ' => {
                                if !buf.is_empty() {
                                    self.push_text(&mut out, &std::mem::take(&mut buf));
                                }
                                if !matches!(out.last(), Some(Node::Space) | None) {
                                    out.push(Node::Space);
                                }
                            }
                            '~' => buf.push('\u{a0}'),
                            c => buf.push(c),
                        }
                    }
                    if !buf.is_empty() {
                        self.push_text(&mut out, &buf);
                    }
                }
                Piece::Opaque(id) => self.list(&[*id], &mut out),
            }
        }
        while matches!(out.last(), Some(Node::Space)) {
            out.pop();
        }
        out
    }

    /// Replaces `#n` in text pieces by the pieces of argument `n`.
    fn kv_subst(pieces: Vec<Piece<NodeId>>, args: &[Vec<Piece<NodeId>>]) -> Vec<Piece<NodeId>> {
        let mut out = Vec::new();
        for p in pieces {
            let Piece::Text(t) = p else {
                out.push(p);
                continue;
            };
            let mut rest = t.as_str();
            while let Some(i) = rest.find('#') {
                let digit = rest[i + 1..].chars().next().and_then(|c| c.to_digit(10));
                match digit {
                    Some(d) if d >= 1 => {
                        if i > 0 {
                            out.push(Piece::Text(rest[..i].to_string()));
                        }
                        if let Some(a) = args.get(d as usize - 1) {
                            out.extend(a.iter().cloned());
                        }
                        rest = &rest[i + 2..];
                    }
                    _ => {
                        out.push(Piece::Text(rest[..=i].to_string()));
                        rest = &rest[i + 1..];
                    }
                }
            }
            if !rest.is_empty() {
                out.push(Piece::Text(rest.to_string()));
            }
        }
        out
    }

    /// Commands of the P5e packages; `true` if handled.
    pub(crate) fn boxes_command(
        &mut self,
        id: NodeId,
        name: &str,
        c: &Command,
        out: &mut Vec<Node>,
    ) -> bool {
        let args = &c.args;
        match name {
            "newtcolorbox" | "renewtcolorbox" => {
                let env = self.arg_text(args.get(1)).unwrap_or_default();
                let template = match args.get(4).map(|a| &a.value) {
                    Some(ArgValue::Nodes(n)) => n.clone(),
                    _ => Vec::new(),
                };
                let init = match args.first().map(|a| &a.value) {
                    Some(ArgValue::Nodes(n)) => n.clone(),
                    _ => Vec::new(),
                };
                let default = match args.get(3).map(|a| &a.value) {
                    Some(ArgValue::Nodes(n)) => Some(n.clone()),
                    _ => None,
                };
                self.pkg.boxes.tcb.insert(
                    env,
                    TcbDef {
                        template,
                        init,
                        default,
                    },
                );
            }
            "tcbset" => {
                let p = self.arg_pieces(args.first());
                if !self.pkg.boxes.tcbset.is_empty() {
                    self.pkg.boxes.tcbset.push(Piece::Text(",".into()));
                }
                self.pkg.boxes.tcbset.extend(p);
            }
            "tcbsubtitle" => self.tcbsubtitle(id, c, out),
            "tcbuselibrary" | "includecomment" | "excludecomment" | "listofalgorithms" => {}
            "captionsetup" => {
                // \captionsetup[kind]{keys}
                let kind = self.arg_text(args.first()).unwrap_or_default();
                let items = keyval::parse(self.arg_pieces(args.get(1)));
                // `type=figure` (caption package): `\caption` works outside a float until
                // the group or environment ends (`build.rs` restores `in_float`); the
                // other keys of such a local setup are not made document-wide
                if let Some(t) = items.iter().find(|it| it.key == "type") {
                    if self.in_float.is_none() {
                        let v = t.value.as_deref().map(|v| self.kv_text(v));
                        self.in_float = Some(match v.as_deref() {
                            Some("table") => FloatKind::Table,
                            _ => FloatKind::Figure,
                        });
                    }
                    return true;
                }
                for it in items {
                    let v = it
                        .value
                        .as_deref()
                        .map(|v| self.kv_text(v))
                        .unwrap_or_default();
                    self.settings.caption.push((kind.clone(), it.key, v));
                }
            }
            "DeclareCaptionFont" => {
                // \DeclareCaptionFont{name}{code}: a font key value of its own
                let name = self.arg_text(args.first()).unwrap_or_default();
                let code = self.arg_src(args.get(1)).unwrap_or_default();
                self.settings
                    .caption
                    .push((format!("#font:{name}"), String::new(), code));
            }
            "captionof" => {
                // \captionof*{kind}[short]{text}: a caption outside a float
                let kind = match self.arg_text(args.get(1)).as_deref() {
                    Some("table") => FloatKind::Table,
                    _ => FloatKind::Figure,
                };
                let saved = self.in_float.replace(kind);
                let mut fake = c.clone();
                fake.args = [0, 2, 3]
                    .iter()
                    .filter_map(|&i| args.get(i).cloned())
                    .collect();
                self.caption(&fake, out);
                self.in_float = saved;
            }
            "newblock" => {
                // natbib/LaTeX \newblock (not openbib): \hskip .11em plus .33em minus .07em
                out.push(Node::HSpace {
                    len: LengthExpr(".11em plus .33em minus .07em".into()),
                    star: false,
                });
            }
            "nicefrac" => {
                // \nicefrac{a}{b}: raised small numerator, slash, small denominator
                let num = self.conv_arg(args.get(1));
                let den = self.conv_arg(args.get(2));
                out.push(Node::NiceFrac { num, den });
            }
            "adjustbox" => {
                let keys = self.adjust_keys(args.first());
                let body = self.conv_arg(args.get(1));
                out.push(Node::Box {
                    kind: BoxKind::Adjust(Box::new(keys)),
                    body,
                });
            }
            _ => return false,
        }
        true
    }

    fn adjust_keys(&mut self, a: Option<&folio_syntax::ast::Arg>) -> crate::tree::AdjustSpec {
        let items = keyval::parse(self.arg_pieces(a));
        let mut k = crate::tree::AdjustSpec::default();
        for it in &items {
            let v = it.value.as_deref().map(|v| self.kv_text(v));
            match it.key.as_str() {
                "width" => k.width = v.map(LengthExpr),
                "height" => k.height = v.map(LengthExpr),
                "totalheight" => {
                    k.height = v.map(LengthExpr);
                    k.total = true;
                }
                "max width" => k.max_width = v.map(LengthExpr),
                "max height" | "max totalheight" => k.max_height = v.map(LengthExpr),
                "scale" => {
                    // scale=f or scale={fx}{fy}: the horizontal factor
                    let v = v.unwrap_or_default();
                    let first = v
                        .trim_start_matches('{')
                        .split('}')
                        .next()
                        .unwrap_or("")
                        .to_string();
                    k.scale = keyval::parse_factor(&first);
                }
                "center" => k.center = true,
                "keepaspectratio" | "valign" | "vspace" | "margin" | "padding" => {}
                other => {
                    if let Some(sp) = a.and_then(|a| a.span) {
                        self.warn_once(
                            &format!("adjustbox:{other}"),
                            sp,
                            format!("adjustbox key `{other}` is not supported; ignored"),
                        );
                    }
                }
            }
        }
        k
    }

    /// Environments of the P5e packages; `true` if handled.
    pub(crate) fn boxes_environment(
        &mut self,
        id: NodeId,
        name: &str,
        e: &Environment,
        out: &mut Vec<Node>,
    ) -> bool {
        match name {
            "tcolorbox" => {
                let own = self.arg_pieces(e.args.first());
                self.tcolorbox(id, Vec::new(), own, e, out);
            }
            "comment" => {}
            "adjustbox" => {
                let keys = self.adjust_keys(e.args.first());
                let mut body = Vec::new();
                // collectbox's \ignorespaces .. \unskip: a space that follows silent
                // definitions at the start is kept (the \ignorespaces stopped at them),
                // a trailing one is removed (SPEC §5.8)
                self.list(&e.body, &mut body);
                let lead = body
                    .iter()
                    .take_while(|n| matches!(n, Node::Space | Node::ParBreak))
                    .count();
                body.drain(..lead);
                if self.leading_space_after_definitions(&e.body) {
                    body.insert(0, Node::ControlSpace);
                }
                while matches!(body.last(), Some(Node::Space | Node::ParBreak)) {
                    body.pop();
                }
                out.push(Node::Box {
                    kind: BoxKind::Adjust(Box::new(keys)),
                    body,
                });
            }
            // without wrapfig the environment is undefined (W0002): its body is text
            "wrapfigure" | "wraptable" if !self.settings.packages.contains_key("wrapfig") => {
                return false;
            }
            "wrapfigure" | "wraptable" => {
                let kind = if name == "wrapfigure" {
                    FloatKind::Figure
                } else {
                    FloatKind::Table
                };
                let lines = self
                    .arg_text(e.args.first())
                    .and_then(|s| s.trim().parse::<u32>().ok());
                let side = self
                    .arg_text(e.args.get(1))
                    .and_then(|s| s.trim().chars().next())
                    .unwrap_or('r');
                let overhang = self
                    .arg_src(e.args.get(2))
                    .filter(|s| !s.is_empty())
                    .map(LengthExpr);
                let width = LengthExpr(self.arg_src(e.args.get(3)).unwrap_or_default());
                let saved = (
                    self.in_float.replace(kind),
                    std::mem::take(&mut self.float_pending_labels),
                    std::mem::replace(&mut self.float_has_caption, false),
                );
                let mut body = Vec::new();
                self.list(&e.body, &mut body);
                for (key, _) in std::mem::take(&mut self.float_pending_labels) {
                    self.bind_label(&key);
                }
                self.in_float = saved.0;
                self.float_pending_labels = saved.1;
                self.float_has_caption = saved.2;
                out.push(Node::Wrap(Box::new(WrapFloat {
                    kind,
                    lines,
                    side,
                    overhang,
                    width,
                    body,
                })));
            }
            _ => {
                let Some(def) = self.pkg.boxes.tcb.get(name).cloned() else {
                    return false;
                };
                let mut args: Vec<Vec<Piece<NodeId>>> =
                    e.args.iter().map(|a| self.arg_pieces(Some(a))).collect();
                // an omitted optional first argument takes the definition's default
                if let Some(d) = &def.default {
                    let given =
                        matches!(e.args.first().map(|a| &a.value), Some(ArgValue::Nodes(_)));
                    if !given {
                        let mut p = Vec::new();
                        self.kv_pieces(d, &mut p);
                        if args.is_empty() {
                            args.push(p);
                        } else {
                            args[0] = p;
                        }
                    }
                }
                let mut t = Vec::new();
                self.kv_pieces(&def.template, &mut t);
                let t = Self::kv_subst(t, &args);
                let mut init = Vec::new();
                self.kv_pieces(&def.init, &mut init);
                self.tcolorbox(id, init, t, e, out);
            }
        }
        true
    }

    /// The body starts (after spaces) with commands that typeset nothing and end in a
    /// braced argument, followed by a space: TeX keeps that space.
    fn leading_space_after_definitions(&self, ids: &[NodeId]) -> bool {
        let mut seen = false;
        for &id in ids {
            match self.ast.kind(id) {
                NodeKind::Space => {
                    if seen {
                        return true;
                    }
                }
                NodeKind::Comment(_) => {}
                NodeKind::Command(c) => {
                    let silent = matches!(
                        self.ast.str(c.name),
                        "newcolumntype"
                            | "setlength"
                            | "addtolength"
                            | "newcommand"
                            | "renewcommand"
                            | "providecommand"
                            | "definecolor"
                            | "colorlet"
                            | "captionsetup"
                    );
                    if !silent {
                        return false;
                    }
                    seen = true;
                }
                _ => return false,
            }
        }
        false
    }

    fn tcolorbox(
        &mut self,
        id: NodeId,
        init: Vec<Piece<NodeId>>,
        own: Vec<Piece<NodeId>>,
        e: &Environment,
        out: &mut Vec<Node>,
    ) {
        let mut all = self.pkg.boxes.tcbset.clone();
        for part in [init, own] {
            if !part.is_empty() {
                all.push(Piece::Text(",".into()));
                all.extend(part);
            }
        }
        self.tcolorbox_of(id, all, &e.body, out);
    }

    /// A tcolorbox of the option pieces `all` around the body `body`.
    fn tcolorbox_of(
        &mut self,
        id: NodeId,
        all: Vec<Piece<NodeId>>,
        body_ids: &[NodeId],
        out: &mut Vec<Node>,
    ) {
        let items = self.tcb_expand(keyval::parse(all), 0);
        let mut b = tcb_defaults();
        let mut title: Option<Vec<Piece<NodeId>>> = None;
        let mut fonttitle: Vec<Piece<NodeId>> = Vec::new();
        let mut fontupper: Vec<Piece<NodeId>> = Vec::new();
        let mut subtitle: Vec<Piece<NodeId>> = Vec::new();
        for it in &items {
            if it.key == "subtitle style" {
                subtitle = it.value.clone().unwrap_or_default();
            }
            self.tcb_key(id, it, &mut b, &mut title, &mut fonttitle, &mut fontupper);
        }
        if let Some(t) = title {
            let mut nodes = self.kv_nodes(&fonttitle);
            nodes.extend(self.kv_nodes(&t));
            b.title = Some(nodes);
        }
        let mut body = self.kv_nodes(&fontupper);
        self.pkg
            .boxes
            .parents
            .push((b.clone(), fonttitle, subtitle));
        self.list(body_ids, &mut body);
        self.pkg.boxes.parents.pop();
        b.body = body;
        out.push(Node::TcBox(Box::new(b)));
    }

    /// `\tcbsubtitle[opts]{text}` (tcolorbox.sty): a box of the interior's width
    /// (`oversize`) in the title's colours and font, with `subtitle style` and `opts`.
    fn tcbsubtitle(&mut self, id: NodeId, c: &Command, out: &mut Vec<Node>) {
        let Some((p, fonttitle, style)) = self.pkg.boxes.parents.last().cloned() else {
            let body = self.conv_arg(c.args.get(1));
            out.push(Node::ParBreak);
            out.extend(body);
            out.push(Node::ParBreak);
            return;
        };
        let back = if p.title_filled {
            p.colbacktitle.clone()
        } else {
            p.colframe.clone()
        };
        let mut all =
            vec![Piece::Text(format!(
            "sharp corners, before skip={{0.5\\baselineskip}}, after skip={{0.5\\baselineskip}}, \
             colframe={}, colback={back}, colupper={}, boxsep={}, left={}, right={}, top={}, \
             bottom={}, boxrule={}, leftrule=0pt, rightrule=0pt, oversize, fontupper=",
            p.colframe, p.coltitle, p.boxsep.0, p.pad[0].0, p.pad[1].0, p.pad_title[2].0,
            p.pad_title[3].0, p.titlerule.0
        ))];
        all.push(Piece::Text("{".into()));
        all.extend(fonttitle);
        all.push(Piece::Text("}".into()));
        if !style.is_empty() {
            all.push(Piece::Text(",".into()));
            all.extend(style);
        }
        let own = self.arg_pieces(c.args.first());
        if !own.is_empty() {
            all.push(Piece::Text(",".into()));
            all.extend(own);
        }
        let body: Vec<NodeId> = match c.args.get(1).map(|a| &a.value) {
            Some(ArgValue::Nodes(n)) => n.clone(),
            _ => Vec::new(),
        };
        self.tcolorbox_of(id, all, &body, out);
    }

    /// pgfkeys' style handlers: `name/.style={..}` (re)defines a style,
    /// `name/.append style={..}` adds to it, other handlers (`.code`, `.store in`, ..)
    /// are skipped, and a style used as a key is replaced by its keys with `#1` the
    /// key's value (SPEC §5.8).
    fn tcb_expand(&mut self, items: Vec<Item<NodeId>>, depth: u32) -> Vec<Item<NodeId>> {
        let mut out = Vec::new();
        for it in items {
            if let Some((name, handler)) = it.key.split_once("/.") {
                let name = name.trim().to_string();
                let v = it.value.clone().unwrap_or_default();
                match handler.trim() {
                    "style" => {
                        self.pkg.boxes.tcb_styles.insert(name, v);
                    }
                    "append style" => {
                        let e = self.pkg.boxes.tcb_styles.entry(name).or_default();
                        if !e.is_empty() {
                            e.push(Piece::Text(",".into()));
                        }
                        e.extend(v);
                    }
                    _ => {}
                }
                continue;
            }
            if let Some(style) = self.pkg.boxes.tcb_styles.get(&it.key).cloned() {
                if depth < 16 {
                    let arg = it.value.clone().unwrap_or_default();
                    let body = Self::kv_subst(style, &[arg]);
                    out.extend(self.tcb_expand(keyval::parse(body), depth + 1));
                }
                continue;
            }
            out.push(it);
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn tcb_key(
        &mut self,
        id: NodeId,
        it: &Item<NodeId>,
        b: &mut TcBox,
        title: &mut Option<Vec<Piece<NodeId>>>,
        fonttitle: &mut Vec<Piece<NodeId>>,
        fontupper: &mut Vec<Piece<NodeId>>,
    ) {
        let v = it.value.clone().unwrap_or_default();
        let text = self.kv_text(&v);
        let len = || LengthExpr(text.clone());
        let corners = |v: &str| -> [bool; 4] {
            // NW, NE, SW, SE named by a `sharp corners`/`rounded corners` value
            match v {
                "northwest" => [true, false, false, false],
                "northeast" => [false, true, false, false],
                "southwest" => [false, false, true, false],
                "southeast" => [false, false, false, true],
                "north" => [true, true, false, false],
                "south" => [false, false, true, true],
                "east" => [false, true, false, true],
                "west" => [true, false, true, false],
                "downhill" => [true, false, false, true],
                "uphill" => [false, true, true, false],
                _ => [true; 4],
            }
        };
        match it.key.as_str() {
            "colback" => b.colback = text,
            "colframe" => b.colframe = text,
            "coltitle" => b.coltitle = text,
            "colbacktitle" => {
                b.colbacktitle = text;
                b.title_filled = true;
            }
            "title filled" => b.title_filled = text != "false",
            "title" => *title = Some(v),
            "fonttitle" => *fonttitle = v,
            "fontupper" => *fontupper = v,
            "before upper" | "before upper*" => fontupper.extend(v),
            "boxrule" => {
                b.rules = [len(), len(), len(), len()];
                b.titlerule = len();
            }
            "leftrule" => b.rules[0] = len(),
            "rightrule" => b.rules[1] = len(),
            "toprule" => b.rules[2] = len(),
            "bottomrule" => b.rules[3] = len(),
            "titlerule" => b.titlerule = len(),
            "arc" => b.arc = len(),
            "outer arc" => b.outer_arc = Some(len()),
            "auto outer arc" => b.outer_arc = None,
            "sharpish corners" => {
                b.arc = LengthExpr("0pt".into());
                b.outer_arc = Some(LengthExpr("0pt".into()));
            }
            "size" => tcb_size(b, &text),
            "boxsep" => b.boxsep = len(),
            "left" => {
                b.pad[0] = len();
                b.pad_title[0] = len();
            }
            "right" => {
                b.pad[1] = len();
                b.pad_title[1] = len();
            }
            "leftupper" => b.pad[0] = len(),
            "rightupper" => b.pad[1] = len(),
            "top" => b.pad[2] = len(),
            "bottom" => b.pad[3] = len(),
            "lefttitle" => b.pad_title[0] = len(),
            "righttitle" => b.pad_title[1] = len(),
            "toptitle" => b.pad_title[2] = len(),
            "bottomtitle" => b.pad_title[3] = len(),
            "before skip" => {
                b.skips.0 = len();
                b.balanced = false;
            }
            "after skip" => {
                b.skips.1 = len();
                b.balanced = false;
            }
            "beforeafter skip" => {
                b.skips = (len(), len());
                b.balanced = false;
            }
            "before skip balanced" => b.skips.0 = len(),
            "after skip balanced" => b.skips.1 = len(),
            "beforeafter skip balanced" => {
                b.skips = (len(), len());
                b.balanced = true;
            }
            "nobeforeafter" => {
                b.skips = (LengthExpr("0pt".into()), LengthExpr("0pt".into()));
                b.balanced = false;
            }
            "width" => b.width = Some(len()),
            "sharp corners" => {
                let c = corners(&text);
                for k in 0..4 {
                    if c[k] {
                        b.rounded[k] = false;
                    }
                }
            }
            "rounded corners" => {
                let c = corners(&text);
                for k in 0..4 {
                    if c[k] {
                        b.rounded[k] = true;
                    }
                }
            }
            "breakable" => b.breakable = text != "false",
            "unbreakable" => b.breakable = false,
            "halign" | "halign upper" => b.center = text == "center",
            "coltext" | "colupper" => b.coltext = Some(text),
            "frame hidden" => b.frame_hidden = true,
            "interior hidden" => b.interior_hidden = true,
            "oversize" => b.oversize = true,
            // drawing engines and skins do not change the layout of a standard box
            "enhanced"
            | "standard"
            | "skin"
            | "boxed title"
            | "parbox"
            | "autoparskip"
            | "noparskip"
            | "drop shadow"
            | "drop fuzzy shadow"
            | "shadow"
            | "opacityback"
            | "opacityframe"
            | "code"
            | "label"
            | "nophantom"
            | "float"
            | "floatplacement"
            | "attach boxed title to top center"
            | "attach boxed title to top left"
            | "boxed title style"
            | "pad at break"
            | "pad at break*"
            | "segmentation style"
            | "arc is curved"
            | "subtitle style"
            | "colbacklower"
            | "fontlower" => {}
            other => self.warn_once(
                &format!("tcolorbox:{other}"),
                self.ast.span(id),
                format!("tcolorbox option `{other}` is not supported; ignored"),
            ),
        }
    }
}

/// tcolorbox's defaults (`reset@core`, `size=normal`): SPEC §5.8.
fn tcb_defaults() -> TcBox {
    let l = |s: &str| LengthExpr(s.to_string());
    TcBox {
        title: None,
        body: Vec::new(),
        colback: "black!5!white".into(),
        colframe: "black!75!white".into(),
        coltitle: "white".into(),
        colbacktitle: "black!50!white".into(),
        coltext: None,
        rules: [l("0.5mm"), l("0.5mm"), l("0.5mm"), l("0.5mm")],
        titlerule: l("0.5mm"),
        arc: l("1mm"),
        outer_arc: None,
        boxsep: l("1mm"),
        pad: [l("4mm"), l("4mm"), l("2mm"), l("2mm")],
        pad_title: [l("4mm"), l("4mm"), l("0pt"), l("0pt")],
        skips: (
            l("0.5\\baselineskip plus 2pt"),
            l("0.5\\baselineskip plus 2pt"),
        ),
        balanced: true,
        width: None,
        rounded: [true; 4],
        title_filled: false,
        breakable: false,
        center: false,
        frame_hidden: false,
        interior_hidden: false,
        oversize: false,
    }
}

/// tcolorbox's `size=..` presets: rules, `boxsep`, `left`/`right`/`top`/`bottom`,
/// `toptitle`/`bottomtitle` and the arcs.
fn tcb_size(b: &mut TcBox, v: &str) {
    let l = |s: &str| LengthExpr(s.to_string());
    let (rule, sep, lr, tb, arc, outer): (&str, &str, &str, &str, &str, Option<&str>) = match v {
        "title" => ("0.4mm", "1mm", "2mm", "0.25mm", "0.75mm", None),
        "small" => ("0.3mm", "1mm", "1mm", "0pt", "0.5mm", None),
        "fbox" => ("0.4pt", "3pt", "0pt", "0pt", "1pt", None),
        "tight" => ("0.4pt", "0pt", "0pt", "0pt", "0pt", Some("0pt")),
        "minimal" => ("0pt", "0pt", "0pt", "0pt", "0pt", Some("0pt")),
        _ => ("0.5mm", "1mm", "4mm", "2mm", "1mm", None),
    };
    b.rules = [l(rule), l(rule), l(rule), l(rule)];
    b.titlerule = l(rule);
    b.boxsep = l(sep);
    b.pad = [l(lr), l(lr), l(tb), l(tb)];
    b.pad_title[0] = l(lr);
    b.pad_title[1] = l(lr);
    b.pad_title[2] = l("0pt");
    b.pad_title[3] = l("0pt");
    b.arc = l(arc);
    b.outer_arc = outer.map(l);
}

#[cfg(test)]
mod tests {
    use crate::testing::compile_body;

    /// SPEC §5.8: caption's `\captionsetup{type=figure}` makes `\caption` work outside a
    /// float until the group ends; after it a `\caption` is outside a float again.
    #[test]
    fn s5_8_captionsetup_type_outside_a_float() {
        let c = compile_body(
            "caption",
            "{\\captionsetup{type=figure}\\caption{Teaser}}\n\nText.",
        );
        assert!(!c.codes().contains(&"W0312"), "{:?}", c.codes());
        let Some(t) = c.text() else { return };
        assert!(t.contains("Figure 1: Teaser"), "{t}");
    }
}
