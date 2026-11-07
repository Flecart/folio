//! Builder cases for the beamer class (SPEC §5.10, ADR-0014): frames become one
//! `BNode::Slide` per overlay slide, overlay commands choose or cover material, sections
//! feed the navigation, templates (headline, footline, frame title, sidebars) are built
//! per slide, and the colour and font model resolves `\usebeamercolor`/`\usebeamerfont`.

use crate::build::Builder;
use crate::packages::beamer::overlay::{Eval, Mode, Overlay, Spec};
use crate::packages::beamer::style::Styles;
use crate::packages::beamer::themes::{self, BlockStyle, ItemStyle, TocStyle};
use crate::packages::beamer::{
    BNode, BeamerDoc, ColorBox, Cover, Mark, Nav, NavSection, NavSub, Shape, Slide, SlideGeom, Toc,
};
use crate::tree::{
    BoxKind, ColorDecl, FontDecl, LengthExpr, ListKind, Node, ParDecl, Series, Shape as FShape,
    Size,
};
use folio_diag::Span;
use folio_layout::{Color, Scaled};
use folio_syntax::ast::{Arg, ArgShape, ArgValue, Command, Environment};
use folio_syntax::NodeId;
use std::collections::BTreeMap;

/// A template: code from `\setbeamertemplate{x}{code}`/`\defbeamertemplate`, or a
/// predefined option folio implements natively (`[ball]`, `[rounded]`).
#[derive(Clone, Debug)]
enum Tpl {
    Code(Vec<NodeId>),
    Pre(String),
}

/// The overlay state of the slide being built.
#[derive(Clone, Debug)]
struct FrameCx {
    ov: Overlay,
    /// An `\onslide`/`\pause` cover region is open.
    onslide: bool,
    /// Default overlay specification of the frame (`[<+->]`).
    default: Option<String>,
    /// Default specifications of the open lists, innermost last.
    list_defaults: Vec<Option<String>>,
    title: Vec<Node>,
    subtitle: Vec<Node>,
    /// `\note`s of the slide (`show notes`).
    notes: Vec<Node>,
}

/// The inner theme's choices.
#[derive(Clone, Debug)]
struct Inner {
    items: [ItemStyle; 3],
    enums: ItemStyle,
    blocks: BlockStyle,
    title_rounded: bool,
    title_shadow: bool,
    toc: TocStyle,
    theorems_numbered: bool,
    captions_numbered: bool,
}

impl Default for Inner {
    fn default() -> Self {
        Inner {
            items: [ItemStyle::Triangle; 3],
            enums: ItemStyle::Default,
            blocks: BlockStyle::Default,
            title_rounded: false,
            title_shadow: false,
            toc: TocStyle::Default,
            theorems_numbered: false,
            captions_numbered: false,
        }
    }
}

/// The builder's beamer state (`Builder::beamer`).
#[derive(Debug, Default)]
pub(crate) struct BeamerState {
    mode: Mode,
    styles: Styles,
    templates: BTreeMap<String, Tpl>,
    named: BTreeMap<(String, String), Vec<NodeId>>,
    added: BTreeMap<String, (Vec<NodeId>, Vec<NodeId>)>,
    cover: Cover,
    default_spec: Option<String>,
    frame_cx: Option<FrameCx>,
    frame: u32,
    sections: Vec<NavSection>,
    cur: (Option<usize>, Option<usize>),
    at_begin: BTreeMap<&'static str, (Option<Vec<NodeId>>, Vec<NodeId>)>,
    frames_by_label: BTreeMap<String, (Vec<Arg>, Vec<NodeId>)>,
    short: BTreeMap<&'static str, Vec<Node>>,
    long: BTreeMap<&'static str, Vec<Node>>,
    inner: Inner,
    geom: SlideGeom,
    paper: (Scaled, Scaled),
    show_notes: bool,
    depth: u32,
    article: bool,
    nav_off: bool,
    compress: bool,
    section_no: u32,
    subsection_no: u32,
    unknown_themes: Vec<String>,
    background: Option<Vec<NodeId>>,
    /// Material is being skipped: a bare `\mode<m>` for another mode.
    mode_skip: bool,
    /// Title data built again when used (it has inserts).
    lazy: BTreeMap<&'static str, Command>,
    /// The options of the theme files spliced so far, by file stem.
    theme_opts: BTreeMap<String, String>,
    /// `\maketitle` outside a frame makes one (plain with metropolis).
    title_frame: bool,
    title_frame_plain: bool,
    /// The last slide built (a `\note` after a frame belongs to it).
    last_slide: Option<Box<Slide>>,
}

/// What an overlay command around `\item`s does on the slide being built.
pub(crate) enum Wrapped {
    /// Its material is left out (`\only`).
    Omitted,
    /// Its material is there, covered or not.
    Shown(Vec<NodeId>, Option<Cover>),
}

/// Commands whose first argument beamer adds as an overlay specification (`\textbf<2>`).
const OVERLAY_WRAPPED: &[&str] = &[
    "textbf",
    "textit",
    "textsl",
    "textsc",
    "texttt",
    "textsf",
    "textrm",
    "textup",
    "textmd",
    "textnormal",
    "emph",
    "color",
    "textcolor",
    "includegraphics",
    "hyperlink",
    "label",
    "footnote",
    // `\section<article>{..}`: a mode specification (beamerbasesection.sty)
    "section",
    "subsection",
    "subsubsection",
];

fn ov_spec(a: Option<&Arg>) -> bool {
    a.is_some_and(|a| a.shape == ArgShape::Delimited('<', '>'))
}

fn present(a: Option<&Arg>) -> bool {
    matches!(a.map(|a| &a.value), Some(ArgValue::Nodes(_)))
}

impl Builder<'_> {
    fn bm(&mut self) -> &mut BeamerState {
        self.pkg.beamer.get_or_insert_with(Box::default)
    }

    /// `\mode<m>` with its group on a later line (`\mode<article>` + line end + `{..}`):
    /// the group is its argument. Returns the index after the group.
    pub(crate) fn beamer_mode_group(
        &mut self,
        ids: &[NodeId],
        i: usize,
        out: &mut Vec<Node>,
    ) -> Option<usize> {
        self.pkg.beamer.as_ref()?;
        let folio_syntax::NodeKind::Command(c) = self.ast.kind(ids[i]) else {
            return None;
        };
        if self.ast.str(c.name) != "mode" || present(c.args.get(2)) || !present(c.args.get(1)) {
            return None;
        }
        let mut j = i + 1;
        while j < ids.len()
            && matches!(
                self.ast.kind(ids[j]),
                folio_syntax::NodeKind::Space
                    | folio_syntax::NodeKind::ParBreak
                    | folio_syntax::NodeKind::Comment(_)
            )
        {
            j += 1;
        }
        let folio_syntax::NodeKind::Group(g) = self.ast.kind(*ids.get(j)?) else {
            return None;
        };
        let g = g.clone();
        let c = (**c).clone();
        if self.eval_arg(c.args.get(1)).on {
            self.list(&g, out);
        }
        Some(j + 1)
    }

    /// `true` while a bare `\mode<m>` of another mode is in effect.
    pub(crate) fn beamer_mode_skip(&self) -> bool {
        self.pkg.beamer.as_ref().is_some_and(|b| b.mode_skip)
    }

    /// `true` once `\documentclass{beamer}` or `beamerarticle` set beamer up.
    pub(crate) fn beamer_on(&self) -> bool {
        self.pkg.beamer.is_some()
    }

    /// The text of an overlay specification argument.
    fn spec_of(&self, a: Option<&Arg>) -> Option<Spec> {
        if !ov_spec(a) || !present(a) {
            return None;
        }
        Spec::parse(&self.arg_src(a)?)
    }

    /// Evaluates a specification for the slide being built (outside frames: shown,
    /// unless it names another mode).
    fn eval_spec(&mut self, spec: &Spec) -> Eval {
        let mode = self.pkg.beamer.as_ref().map_or(Mode::Beamer, |b| b.mode);
        match self.pkg.beamer.as_mut().and_then(|b| b.frame_cx.as_mut()) {
            Some(cx) => cx.ov.eval(spec),
            None => Overlay::new(1, mode).eval(spec),
        }
    }

    /// A specification inside a TikZ picture (`\draw<2->`, `\only<3>{..}`): `None`
    /// outside beamer, else whether the material is on this slide (SPEC §5.10.2).
    pub(crate) fn beamer_tikz_spec(&mut self, spec: &str) -> Option<bool> {
        self.pkg.beamer.as_ref()?;
        let s = Spec::parse(spec)?;
        Some(self.eval_spec(&s).on)
    }

    /// `\pause` inside a TikZ picture: `None` outside a frame, else whether what
    /// follows is on this slide.
    pub(crate) fn beamer_tikz_pause(&mut self) -> Option<bool> {
        let cx = self.pkg.beamer.as_mut()?.frame_cx.as_mut()?;
        Some(cx.ov.pause(None))
    }

    fn eval_arg(&mut self, a: Option<&Arg>) -> Eval {
        match self.spec_of(a) {
            Some(s) => self.eval_spec(&s),
            None => Eval {
                on: true,
                actions: Vec::new(),
            },
        }
    }

    // ------------------------------------------------------------ class setup

    /// `\documentclass[opts]{beamer}` (SPEC §5.10.1).
    pub(crate) fn beamer_class(&mut self, options: &[String], article: bool) {
        let mut aspect = "43".to_string();
        let mut mode = if article { Mode::Article } else { Mode::Beamer };
        let mut size = 11;
        let mut valign_t = false;
        for o in options {
            let (k, v) = o.split_once('=').unwrap_or((o.as_str(), ""));
            match k.trim() {
                "aspectratio" => aspect = v.trim().to_string(),
                "handout" => mode = Mode::Handout,
                "trans" => mode = Mode::Trans,
                "8pt" | "9pt" | "10pt" | "smaller" => size = 10,
                "12pt" | "bigger" | "14pt" | "17pt" | "20pt" => size = 12,
                "t" => valign_t = true,
                _ => {}
            }
        }
        let paper = crate::packages::beamer::paper_size(&aspect);
        let st = self.bm();
        st.mode = mode;
        st.paper = paper;
        st.article = article;
        let cm = Scaled::parse("1cm").unwrap_or_default();
        st.geom = SlideGeom {
            left: cm,
            right: cm,
            ..SlideGeom::default()
        };
        if valign_t {
            st.default_spec = None;
        }
        if article {
            return;
        }
        self.class.size = size;
        self.class.paper = "beamer".into();
        self.settings.page_style = "empty".into();
        self.settings.colors.load_options(&[]);
        self.settings.hyperref = true;
        // beamer's list parameters (beamerbaselocalstructure.sty)
        for (k, v) in [
            ("topsep", "3pt plus 2pt minus 2.5pt"),
            ("parsep", "0pt"),
            ("itemsep", "3pt plus 2pt minus 3pt"),
            ("leftmargini", "2em"),
            ("leftmarginii", "2em"),
            ("leftmarginiii", "2em"),
            ("labelsep", "0.5em"),
            ("@listii:topsep", "2pt plus 1pt minus 2pt"),
            ("@listii:parsep", "0pt plus 1pt"),
            ("@listii:itemsep", "0pt plus 1pt"),
            ("@listiii:topsep", "2pt plus 1pt minus 2pt"),
            ("@listiii:parsep", "0pt plus 1pt"),
            ("@listiii:itemsep", "0pt plus 1pt"),
            ("partopsep", "0pt"),
            ("parindent", "0pt"),
        ] {
            self.settings
                .lengths
                .push((k.to_string(), LengthExpr(v.to_string()), false));
        }
        self.settings
            .names
            .insert("familydefault".into(), "sfdefault".into());
        if valign_t {
            self.settings.names.insert("@beamer@t".into(), "1".into());
        }
    }

    // ------------------------------------------------------------ dispatch

    /// The beamer commands; `false` for others (SPEC §5.10).
    #[allow(clippy::too_many_lines)]
    pub(crate) fn beamer_command(
        &mut self,
        id: NodeId,
        name: &str,
        c: &Command,
        span: Span,
        out: &mut Vec<Node>,
    ) -> bool {
        if self.pkg.beamer.is_none() {
            return false;
        }
        let a = |i: usize| c.args.get(i);
        // overlay-aware versions of ordinary commands: the specification decides, the
        // rest of the arguments go to the ordinary command
        if OVERLAY_WRAPPED.contains(&name) && ov_spec(a(0)) {
            let ev = self.eval_arg(a(0));
            let mut c2 = c.clone();
            c2.args.remove(0);
            if name == "hyperlink" && ov_spec(c2.args.last()) {
                c2.args.pop();
            }
            if ev.on {
                self.command(id, &c2, out);
            } else {
                match name {
                    "includegraphics" | "color" | "label" | "footnote" | "section"
                    | "subsection" | "subsubsection" => {}
                    "textcolor" => out.extend(self.conv_arg(c2.args.get(2))),
                    "hyperlink" => out.extend(self.conv_arg(c2.args.get(1))),
                    _ => out.extend(self.conv_arg(c2.args.first())),
                }
            }
            return true;
        }
        match name {
            "folio@themeoptions" => {
                // the options of a theme file (`\useoutertheme[width=2cm]{sidebar}`)
                let n = self.arg_text(a(0)).unwrap_or_default();
                let o = self.arg_text(a(1)).unwrap_or_default();
                self.bm().theme_opts.insert(n, o);
            }
            "folio@sidebartheme" => self.sidebar_theme(),
            "geometry" if !self.bm().article => {
                // beamer's page is its paper (SPEC §5.10.1): `paperwidth`, `paperheight`,
                // `papersize={w,h}` change it
                let keys = self.arg_src(a(0)).unwrap_or_default();
                for (k, v) in crate::keyval::pairs(&keys) {
                    let v = crate::keyval::strip_braces(v.trim()).to_string();
                    let st = self.bm();
                    match k.trim() {
                        "paperwidth" => {
                            if let Some(x) = Scaled::parse(&v) {
                                st.paper.0 = x;
                            }
                        }
                        "paperheight" => {
                            if let Some(x) = Scaled::parse(&v) {
                                st.paper.1 = x;
                            }
                        }
                        "papersize" => {
                            if let Some((w, h)) = v.split_once(',') {
                                if let (Some(w), Some(h)) =
                                    (Scaled::parse(w.trim()), Scaled::parse(h.trim()))
                                {
                                    st.paper = (w, h);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            // ---- class-level settings
            "mode" => {
                let ok = self.eval_arg(a(1)).on;
                if !present(a(2)) {
                    // `\mode<m>` alone: the following material is mode m's
                    self.bm().mode_skip = !ok;
                    return true;
                }
                if ok {
                    let mut inner = Vec::new();
                    let ids = a(2)
                        .and_then(Arg::nodes)
                        .map(<[_]>::to_vec)
                        .unwrap_or_default();
                    self.list(&ids, &mut inner);
                    out.extend(inner);
                }
            }
            "usetheme" | "usecolortheme" | "usefonttheme" | "useoutertheme" => {
                // shipped and local theme files are spliced in front of the command
                // (`beamer/themes.rs`); what is left here is a theme folio does not have
                let t = self.arg_text(a(1)).unwrap_or_default();
                for t in t.split(',').map(str::trim).filter(|t| !t.is_empty()) {
                    if !themes::is_known(name, t)
                        && !self.bm().unknown_themes.contains(&t.to_string())
                    {
                        self.bm().unknown_themes.push(t.to_string());
                        self.warn_once(
                            &format!("beamertheme:{t}"),
                            span,
                            format!(
                                "beamer theme `{t}` is not one folio ships and has no local file; \
                                 the default theme is used (SPEC §5.10.5)"
                            ),
                        );
                    }
                }
            }
            "useinnertheme" => {
                let opts = self.arg_text(a(0)).unwrap_or_default();
                let t = self.arg_text(a(1)).unwrap_or_default();
                self.inner_theme(&t, &opts);
            }
            "setbeamercolor" => {
                let star = matches!(a(0).map(|x| &x.value), Some(ArgValue::Bool(true)));
                let n = self.arg_text(a(1)).unwrap_or_default();
                let k = self.arg_src(a(2)).unwrap_or_default();
                self.bm().styles.set_color(&n, &k, star);
            }
            "setbeamerfont" => {
                let star = matches!(a(0).map(|x| &x.value), Some(ArgValue::Bool(true)));
                let n = self.arg_text(a(1)).unwrap_or_default();
                let k = self.arg_src(a(2)).unwrap_or_default();
                self.bm().styles.set_font(&n, &k, star);
            }
            "usebeamercolor" => {
                let which = self.arg_text(a(1)).unwrap_or_default();
                let n = self.arg_text(a(2)).unwrap_or_default();
                let (fg, bg) = self.bcolor(&n);
                if let Some(f) = fg {
                    self.settings.colors.define("fg", f);
                }
                if let Some(b) = bg {
                    self.settings.colors.define("bg", b);
                }
                if which.is_empty() || which == "fg" {
                    if let Some(f) = fg {
                        out.push(Node::Color(ColorDecl::Text(f)));
                    }
                } else if which == "bg" {
                    if let Some(b) = bg {
                        out.push(Node::Color(ColorDecl::Text(b)));
                    }
                }
            }
            "ifbeamercolorempty" => {
                let which = self.arg_text(a(0)).unwrap_or_default();
                let n = self.arg_text(a(1)).unwrap_or_default();
                let (fg, bg) = self.bcolor(&n);
                let empty = if which == "bg" {
                    bg.is_none()
                } else {
                    fg.is_none()
                };
                out.extend(self.conv_arg(a(if empty { 2 } else { 3 })));
            }
            "usebeamerfont" => {
                let n = self.arg_text(a(1)).unwrap_or_default();
                out.extend(self.bfont(&n).into_iter().map(Node::Font));
            }
            "setbeamertemplate" => self.set_template(c),
            "defbeamertemplate" => {
                let star = matches!(a(0).map(|x| &x.value), Some(ArgValue::Bool(true)));
                let el = self.arg_text(a(1)).unwrap_or_default();
                let pre = self.arg_text(a(2)).unwrap_or_default();
                let ids = a(5)
                    .and_then(Arg::nodes)
                    .map(<[_]>::to_vec)
                    .unwrap_or_default();
                let st = self.bm();
                st.named.insert((el.clone(), pre), ids.clone());
                if star {
                    st.templates.insert(el, Tpl::Code(ids));
                }
            }
            "addtobeamertemplate" => {
                let el = self.arg_text(a(0)).unwrap_or_default();
                let pre = a(1)
                    .and_then(Arg::nodes)
                    .map(<[_]>::to_vec)
                    .unwrap_or_default();
                let post = a(2)
                    .and_then(Arg::nodes)
                    .map(<[_]>::to_vec)
                    .unwrap_or_default();
                let e = self.bm().added.entry(el).or_default();
                e.0.extend(pre);
                e.1.extend(post);
            }
            "usebeamertemplate" => {
                let el = self.arg_text(a(3)).unwrap_or_default();
                out.extend(self.template(&el));
            }
            "setbeamersize" => {
                let keys = self.arg_src(a(0)).unwrap_or_default();
                self.beamer_size(&keys);
            }
            "setbeamercovered" => {
                let keys = self.arg_src(a(0)).unwrap_or_default();
                let mut cover = Cover::Invisible;
                for (k, v) in crate::keyval::pairs(&keys) {
                    match k.trim() {
                        "transparent" => {
                            cover = Cover::Transparent(v.trim().parse().unwrap_or(15));
                        }
                        "dynamic" | "highly dynamic" => cover = Cover::Transparent(10),
                        "invisible" => cover = Cover::Invisible,
                        _ => {}
                    }
                }
                self.bm().cover = cover;
            }
            "beamertemplatetransparentcovered" => self.bm().cover = Cover::Transparent(15),
            "beamertemplatetransparentcovereddynamic" => self.bm().cover = Cover::Transparent(10),
            "beamertemplatenavigationsymbolsempty" => self.bm().nav_off = true,
            "beamertemplateballitem" => self.bm().inner.items = [ItemStyle::Ball; 3],
            "beamertemplatecircleitem" => self.bm().inner.items = [ItemStyle::Circle; 3],
            "beamertemplatetriangleitem" => self.bm().inner.items = [ItemStyle::Triangle; 3],
            "beamertemplatedotitem" => self.bm().inner.items = [ItemStyle::Dot; 3],
            "beamertemplatenumberedcirclesectiontoc" => self.bm().inner.toc = TocStyle::Circle,
            "setbeameroption" => {
                let o = self.arg_text(a(0)).unwrap_or_default();
                if o.trim() == "show notes" {
                    self.bm().show_notes = true;
                }
            }
            "beamerdefaultoverlayspecification" => {
                let s = self.arg_text(a(0)).unwrap_or_default();
                let s = s
                    .trim()
                    .trim_start_matches('<')
                    .trim_end_matches('>')
                    .to_string();
                self.bm().default_spec = if s.is_empty() { None } else { Some(s) };
            }
            "usebackgroundtemplate" => {
                let ids = a(0)
                    .and_then(Arg::nodes)
                    .map(<[_]>::to_vec)
                    .unwrap_or_default();
                self.bm().background = Some(ids);
            }
            // ---- title data
            "title" | "subtitle" | "author" | "institute" | "date" => {
                self.beamer_title(name, c);
            }
            "titlegraphic" | "logo" | "subject" | "keywords" => {
                let n = self.conv_arg(a(0));
                let key = match name {
                    "titlegraphic" => "titlegraphic",
                    "logo" => "logo",
                    _ => return true,
                };
                self.bm().long.insert(key, n);
            }
            "inst" => {
                let t = self.conv_arg(a(0));
                out.push(Node::Box {
                    kind: BoxKind::Sup,
                    body: t,
                });
            }
            "titlepage" | "maketitle" => {
                if self.bm().article {
                    return false;
                }
                if self.bm().frame_cx.is_none() {
                    // outside a frame: a frame of its own (plain and unnumbered with
                    // metropolis)
                    self.bm().title_frame = true;
                    self.frame(&[], &[], out);
                } else {
                    self.title_page(out);
                }
            }
            "folio@maketitleframe" => self.bm().title_frame_plain = true,
            "sectionpage" | "subsectionpage" => {
                // a theme's own `subsection page` template, else the section page's
                if name == "subsectionpage"
                    && matches!(
                        self.bm().templates.get("subsection page"),
                        Some(Tpl::Code(_))
                    )
                {
                    out.extend(self.template("subsection page"));
                } else if let Some(Tpl::Code(_)) = self.bm().templates.get("section page") {
                    out.extend(self.template("section page"));
                } else {
                    let mut t = vec![Node::Par(ParDecl::Centering)];
                    t.extend(self.bfont("section title").into_iter().map(Node::Font));
                    let mut i = Vec::new();
                    self.insert("insertsectionhead", c, &mut i);
                    t.extend(i);
                    let cb = self.colorbox("sep=12pt,center", "section title", t);
                    out.push(Node::Par(ParDecl::Centering));
                    out.push(Node::Beamer(Box::new(BNode::ColorBox(Box::new(cb)))));
                    out.push(Node::ParBreak);
                }
            }
            // ---- frames and overlays
            "frame" => {
                let body = a(3)
                    .and_then(Arg::nodes)
                    .map(<[_]>::to_vec)
                    .unwrap_or_default();
                let mut args = c.args.clone();
                args.truncate(3);
                self.frame(&args, &body, out);
            }
            "againframe" => {
                let l = self.arg_text(a(3)).unwrap_or_default();
                if let Some((args, body)) = self.bm().frames_by_label.get(&l).cloned() {
                    let mut args = args;
                    if ov_spec(a(0)) && present(a(0)) {
                        args[0] = c.args[0].clone();
                    }
                    self.frame(&args, &body, out);
                }
            }
            "frametitle" => {
                let ev = self.eval_arg(a(0));
                if ev.on {
                    let t = self.conv_arg(a(2));
                    if let Some(cx) = self.bm().frame_cx.as_mut() {
                        cx.title = t;
                    } else if self.bm().article {
                        self.article_frametitle(t, out);
                    }
                }
            }
            "framesubtitle" => {
                let ev = self.eval_arg(a(0));
                if ev.on {
                    let t = self.conv_arg(a(1));
                    if let Some(cx) = self.bm().frame_cx.as_mut() {
                        cx.subtitle = t;
                    }
                }
            }
            "pause" => {
                let n = self.arg_text(a(0)).and_then(|s| s.trim().parse().ok());
                let Some(cx) = self.bm().frame_cx.as_mut() else {
                    return true;
                };
                let visible = cx.ov.pause(n);
                let was = cx.onslide;
                cx.onslide = !visible;
                if was {
                    out.push(Node::Beamer(Box::new(BNode::Cover(None))));
                }
                if !visible {
                    let cov = self.bm().cover;
                    out.push(Node::Beamer(Box::new(BNode::Cover(Some(cov)))));
                }
            }
            "onslide" => {
                // \onslide+<..> (visible), \onslide*<..> (only), \onslide<..> (uncover)
                let plus = matches!(a(0).map(|x| &x.value), Some(ArgValue::Bool(true)));
                let star = matches!(a(1).map(|x| &x.value), Some(ArgValue::Bool(true)));
                let ev = self.eval_arg(a(2));
                let cov = if plus {
                    Cover::Invisible
                } else {
                    self.bm().cover
                };
                let Some(cx) = self.bm().frame_cx.as_mut() else {
                    return true;
                };
                let was = cx.onslide;
                cx.onslide = !ev.on && !star;
                if was {
                    out.push(Node::Beamer(Box::new(BNode::Cover(None))));
                }
                if cx.onslide {
                    out.push(Node::Beamer(Box::new(BNode::Cover(Some(cov)))));
                }
            }
            "only" => {
                let spec = if ov_spec(a(0)) && present(a(0)) {
                    a(0)
                } else {
                    a(2)
                };
                if self.eval_arg(spec).on {
                    out.extend(self.conv_arg(a(1)));
                }
            }
            "uncover" | "visible" | "invisible" => {
                let mut ev = self.eval_arg(a(0));
                if name == "invisible" {
                    ev.on = !ev.on;
                }
                let body = self.conv_arg(a(1));
                if ev.on {
                    out.extend(body);
                } else {
                    let cov = if name == "uncover" {
                        self.bm().cover
                    } else {
                        Cover::Invisible
                    };
                    out.push(Node::Beamer(Box::new(BNode::Cover(Some(cov)))));
                    out.extend(body);
                    out.push(Node::Beamer(Box::new(BNode::Cover(None))));
                }
            }
            "alt" => {
                let spec = if ov_spec(a(0)) && present(a(0)) {
                    a(0)
                } else {
                    a(3)
                };
                let ev = self.eval_arg(spec);
                out.extend(self.conv_arg(a(if ev.on { 1 } else { 2 })));
            }
            "temporal" => {
                // before, during, after the specification's slides
                let s = self.spec_of(a(0));
                let i = match (s, self.bm().frame_cx.as_ref().map(|c| c.ov.slide)) {
                    (Some(sp), Some(slide)) => {
                        let ev = self.eval_spec(&sp);
                        if ev.on {
                            2
                        } else {
                            // before or after: compare with the first matching slide
                            let mut probe = Overlay::new(1, Mode::Beamer);
                            let first = (1..=64).find(|&k| {
                                probe.slide = k;
                                probe.pauses = 1;
                                probe.eval(&sp).on
                            });
                            if first.is_some_and(|f| slide < f) {
                                1
                            } else {
                                3
                            }
                        }
                    }
                    _ => 2,
                };
                out.extend(self.conv_arg(a(i)));
            }
            "alert" | "structure" => {
                let ev = self.eval_arg(a(0));
                let body = self.conv_arg(a(1));
                if ev.on {
                    let el = if name == "alert" {
                        "alerted text"
                    } else {
                        "structure"
                    };
                    out.push(self.colored(el, body));
                } else {
                    out.push(Node::Group(body));
                }
            }
            "note" => {
                // `show notes`: a note page after the slide (SPEC §5.10.7)
                if !self.bm().show_notes || !self.eval_arg(a(0)).on {
                    return true;
                }
                let opts = self.arg_text(a(1)).unwrap_or_default();
                let ids = a(2)
                    .and_then(Arg::nodes)
                    .map(<[_]>::to_vec)
                    .unwrap_or_default();
                let mut text = Vec::new();
                if opts.contains("itemize") || opts.contains("enumerate") {
                    let e = Environment {
                        name: c.name,
                        args: Vec::new(),
                        body: ids,
                        math: false,
                        known: true,
                        begin_span: span,
                        end_span: None,
                        dangling: false,
                    };
                    let kind = if opts.contains("enumerate") {
                        ListKind::Enumerate
                    } else {
                        ListKind::Itemize
                    };
                    let n = if kind == ListKind::Enumerate {
                        "enumerate"
                    } else {
                        "itemize"
                    };
                    self.list_env(n, kind, false, &e, &mut text);
                } else {
                    self.list(&ids, &mut text);
                }
                if let Some(cx) = self.bm().frame_cx.as_mut() {
                    cx.notes.extend(text);
                } else if let Some(sl) = self.bm().last_slide.clone() {
                    out.push(self.note_page(&sl, text));
                }
            }
            "framebreak"
            | "noframebreak"
            | "framezoom"
            | "resetcounteronoverlays"
            | "resetcountonoverlays"
            | "DeclareOptionBeamer"
            | "ExecuteOptionsBeamer"
            | "ProcessOptionsBeamer"
            | "opaqueness"
            | "pgfdeclareimage"
            | "AtBeginNote"
            | "AtEndNote"
            | "AtBeginPart"
            | "AtBeginLecture"
            | "beamertemplatebookbibitems"
            | "beamertemplatearticlebibitems"
            | "beamertemplatetextbibitems"
            | "beamertemplatelargetitlepage"
            | "beamertemplateboldpartpage"
            | "beamertemplatesolidbackgroundcolor"
            | "beamertemplateshadingbackground"
            | "beamertemplategridbackground"
            | "defbeamertemplatealias"
            | "defbeamertemplateparent"
            | "donotcoloroutermaths"
            | "donotcolorouterdisplaymaths"
            | "beamerbasecolorhook"
            | "beamerdefaultslideinframe"
            | "partpage" => {}
            "pgfuseimage" | "pgfimage" => {
                let n = self
                    .arg_text(a(if name == "pgfimage" { 1 } else { 0 }))
                    .unwrap_or_default();
                out.push(Node::Image {
                    path: n,
                    opts: Vec::new(),
                });
            }
            "translate" => out.extend(self.conv_arg(a(1))),
            // beamerbasecompatibility.sty: `{\usebeamercolor[fg]{example text}Example: #1}`
            // (`\translate{Example}`: the document's language)
            "ExampleInline" | "BeispielInline" => {
                let word = if name == "BeispielInline" {
                    "Beispiel"
                } else {
                    match crate::language::Language::from_babel(&self.language) {
                        crate::language::Language::German => "Beispiel",
                        crate::language::Language::French => "Exemple",
                        crate::language::Language::Italian => "Esempio",
                        crate::language::Language::Spanish => "Ejemplo",
                        _ => "Example",
                    }
                };
                let mut g = Vec::new();
                if let (Some(f), _) = self.bcolor("example text") {
                    g.push(Node::Color(ColorDecl::Text(f)));
                }
                g.push(Node::Text(format!("{word}:")));
                g.push(Node::Space);
                g.extend(self.conv_arg(a(0)));
                out.push(Node::Group(g));
            }
            "lecture" => {
                // \lecture[short]{title}{label}: \insertlecture
                let t = self.conv_arg(a(1));
                let sh = if present(a(0)) {
                    self.conv_arg(a(0))
                } else {
                    t.clone()
                };
                self.bm().long.insert("lecture", t);
                self.bm().short.insert("lecture", sh);
            }
            "beamergotobutton" | "beamerbutton" | "beamerskipbutton" | "beamerreturnbutton" => {
                let t = self.conv_arg(a(0));
                let (fg, bg) = self.bcolor("button");
                out.push(
                    self.colorbox_node(
                        vec![Node::Font(FontDecl::Size(Size::Tiny))]
                            .into_iter()
                            .chain(t)
                            .collect(),
                        fg,
                        bg,
                        true,
                    ),
                );
            }
            // ---- sectioning and navigation
            "section" | "subsection" | "subsubsection" if !self.bm().article => {
                self.beamer_section(name, c, out);
            }
            "AtBeginSection" | "AtBeginSubsection" | "AtBeginSubsubsection" => {
                let key = match name {
                    "AtBeginSection" => "section",
                    "AtBeginSubsection" => "subsection",
                    _ => "subsubsection",
                };
                let star = if present(a(0)) {
                    Some(
                        a(0).and_then(Arg::nodes)
                            .map(<[_]>::to_vec)
                            .unwrap_or_default(),
                    )
                } else {
                    None
                };
                let body = a(1)
                    .and_then(Arg::nodes)
                    .map(<[_]>::to_vec)
                    .unwrap_or_default();
                self.bm().at_begin.insert(key, (star, body));
            }
            "tableofcontents" if !self.bm().article => {
                let o = self.arg_src(a(0)).unwrap_or_default();
                let toc = self.toc_request(&o);
                out.push(Node::Beamer(Box::new(BNode::Toc(toc))));
            }
            "appendix" => {}
            // ---- inserts (template material)
            n if n.starts_with("insert") => {
                if !self.insert(n, c, out) {
                    return false;
                }
            }
            "strut" if self.bm().depth > 0 => out.push(strut()),
            "leavevmode" => out.push(Node::NoIndent),
            // ---- helpers of the shipped theme files (`beamer/themes/`)
            "folio@framesubtitle" | "folio@framesubtitlebox" => {
                let t = self
                    .bm()
                    .frame_cx
                    .as_ref()
                    .map(|c| c.subtitle.clone())
                    .unwrap_or_default();
                if !t.is_empty() {
                    let mut g: Vec<Node> = self
                        .bfont("framesubtitle")
                        .into_iter()
                        .map(Node::Font)
                        .collect();
                    if let (Some(f), _) = self.bcolor("framesubtitle") {
                        g.push(Node::Color(ColorDecl::Text(f)));
                    }
                    g.push(strut());
                    g.extend(t);
                    g.push(strut());
                    g.push(Node::ParBreak);
                    if name == "folio@framesubtitlebox" {
                        let cb = self.colorbox(
                            "wd=\\beamer@framewidth,leftskip=.3cm,rightskip=.3cm plus1fil",
                            "framesubtitle",
                            g,
                        );
                        out.push(Node::NoIndent);
                        out.push(Node::Beamer(Box::new(BNode::ColorBox(Box::new(cb)))));
                        out.push(Node::ParBreak);
                    } else {
                        out.push(Node::Group(g));
                    }
                }
            }
            "folio@shortinstitute" => {
                let i = self.short("institute");
                if !i.is_empty() {
                    out.push(Node::Tie);
                    out.push(Node::Tie);
                    out.push(Node::Text("(".into()));
                    out.extend(i);
                    out.push(Node::Text(")".into()));
                }
            }
            "folio@compress" => self.bm().compress = true,
            "folio@serif" => {
                self.settings
                    .names
                    .insert("@beamer@serif".into(), "1".into());
                // the serif font theme: `\renewcommand\familydefault{\rmdefault}`
                self.settings
                    .names
                    .insert("familydefault".into(), "\\rmdefault".into());
            }
            "column" => {
                // \column[pos]{width} as a command: handled by the columns environment
            }
            _ => return false,
        }
        true
    }

    /// The beamer environments; `false` for others.
    pub(crate) fn beamer_environment(
        &mut self,
        name: &str,
        e: &Environment,
        out: &mut Vec<Node>,
    ) -> bool {
        if self.pkg.beamer.is_none() {
            return false;
        }
        let article = self.bm().article;
        if matches!(name, "pgfpicture" | "overlayarea") {
            // a picture folio does not draw: its overlay specifications still count
            // slides (SPEC §5.10.2)
            self.beamer_scan_raw(e);
            return false;
        }
        match name {
            "frame" => {
                if article {
                    // beamerarticle: the frame title as `\paragraph*`, then the body
                    if present(e.args.get(3)) {
                        let t = self.conv_arg(e.args.get(3));
                        self.article_frametitle(t, out);
                    }
                    self.list(&e.body.clone(), out);
                    return true;
                }
                let body = e.body.clone();
                self.frame(&e.args, &body, out);
            }
            "block" | "alertblock" | "exampleblock" => {
                let ev = self.eval_arg(e.args.first());
                let title = self.conv_arg(e.args.get(1));
                let mut body = Vec::new();
                self.list(&e.body, &mut body);
                let kind = match name {
                    "alertblock" => " alerted",
                    "exampleblock" => " example",
                    _ => "",
                };
                let node = self.block(kind, title, body);
                self.covered(ev.on, vec![node], out);
            }
            "theorem" | "corollary" | "definition" | "definitions" | "fact" | "example"
            | "examples" | "lemma" | "problem" | "solution" | "proof" => {
                if self.theorems.contains_key(name) && name != "proof" {
                    return false;
                }
                let ev = self.eval_arg(e.args.first());
                let note = if present(e.args.get(1)) {
                    Some(self.conv_arg(e.args.get(1)))
                } else {
                    None
                };
                let head = match name {
                    "theorem" => "Theorem",
                    "corollary" => "Corollary",
                    "definition" => "Definition",
                    "definitions" => "Definitions",
                    "fact" => "Fact",
                    "example" => "Example",
                    "examples" => "Examples",
                    "lemma" => "Lemma",
                    "problem" => "Problem",
                    "solution" => "Solution",
                    _ => "Proof",
                };
                let mut title = vec![Node::Text(head.to_string())];
                if self.bm().inner.theorems_numbered && name != "proof" {
                    self.counters.step("theorem");
                    let n = self.counters.the("theorem");
                    title.push(Node::Text(format!(" {n}")));
                }
                if let Some(n) = note {
                    title.push(Node::Text(" (".into()));
                    title.extend(n);
                    title.push(Node::Text(")".into()));
                }
                let mut body = Vec::new();
                if matches!(name, "theorem" | "corollary" | "fact" | "lemma") {
                    body.push(Node::Font(FontDecl::Shape(FShape::Italic)));
                }
                self.list(&e.body, &mut body);
                let kind = if name.starts_with("example") {
                    " example"
                } else {
                    ""
                };
                if article {
                    out.push(Node::ParBreak);
                    out.push(Node::Group(
                        std::iter::once(Node::Font(FontDecl::Series(Series::Bold)))
                            .chain(title)
                            .collect(),
                    ));
                    out.push(Node::Text(" ".into()));
                    out.push(Node::Group(body));
                    out.push(Node::ParBreak);
                    return true;
                }
                let node = self.block(kind, title, body);
                self.covered(ev.on, vec![node], out);
            }
            "columns" => {
                if article {
                    self.list(&e.body.clone(), out);
                    return true;
                }
                self.columns(e, out);
            }
            "column" => {
                // a column environment outside `columns`: its body
                self.list(&e.body.clone(), out);
            }
            "beamercolorbox" => {
                let opts = self.arg_src(e.args.first()).unwrap_or_default();
                let col = self.arg_text(e.args.get(1)).unwrap_or_default();
                let mut body = Vec::new();
                self.list(&e.body, &mut body);
                let b = self.colorbox(&opts, &col, body);
                out.push(Node::Beamer(Box::new(BNode::ColorBox(Box::new(b)))));
            }
            "beamerboxesrounded" => {
                let mut body = Vec::new();
                self.list(&e.body, &mut body);
                let title = self.conv_arg(e.args.get(1));
                out.push(self.block("", title, body));
            }
            "onlyenv" | "uncoverenv" | "visibleenv" | "invisibleenv" | "alertenv"
            | "structureenv" | "actionenv" => {
                let mut ev = self.eval_arg(e.args.first());
                if name == "invisibleenv" {
                    ev.on = !ev.on;
                }
                if name == "onlyenv" && !ev.on {
                    return true;
                }
                let mut body = Vec::new();
                self.list(&e.body, &mut body);
                match name {
                    "alertenv" | "structureenv" if ev.on => {
                        let el = if name == "alertenv" {
                            "alerted text"
                        } else {
                            "structure"
                        };
                        out.push(self.colored(el, body));
                    }
                    "alertenv" | "structureenv" | "onlyenv" | "actionenv" => out.extend(body),
                    _ => {
                        let cov = if name == "uncoverenv" {
                            self.bm().cover
                        } else {
                            Cover::Invisible
                        };
                        if ev.on {
                            out.extend(body);
                        } else {
                            out.push(Node::Beamer(Box::new(BNode::Cover(Some(cov)))));
                            out.extend(body);
                            out.push(Node::Beamer(Box::new(BNode::Cover(None))));
                        }
                    }
                }
            }
            "altenv" => {
                let ev = self.eval_arg(e.args.first());
                let (b, a2) = if ev.on { (1, 2) } else { (3, 4) };
                out.extend(self.conv_arg(e.args.get(b)));
                let mut body = Vec::new();
                self.list(&e.body, &mut body);
                out.extend(body);
                out.extend(self.conv_arg(e.args.get(a2)));
            }
            "note" => {}
            "overprint" => {
                // the regions between `\onslide<..>` commands, each only on its slides
                let mut on = true;
                let mut region = Vec::new();
                let body = e.body.clone();
                let mut regions: Vec<(bool, Vec<NodeId>)> = Vec::new();
                for id in body {
                    if self.ast.command_name(id) == Some("onslide") {
                        regions.push((on, std::mem::take(&mut region)));
                        let folio_syntax::NodeKind::Command(cc) = self.ast.kind(id) else {
                            continue;
                        };
                        let cc = (**cc).clone();
                        on = self.eval_arg(cc.args.get(2)).on;
                    } else {
                        region.push(id);
                    }
                }
                regions.push((on, region));
                for (on, ids) in regions {
                    if on {
                        self.list(&ids, out);
                    }
                }
            }
            "figure" | "table" | "figure*" | "table*" if self.bm().frame_cx.is_some() => {
                // beamer's figures and tables do not float
                let kind = if name.starts_with("figure") {
                    "Figure"
                } else {
                    "Table"
                };
                let saved = self
                    .bm()
                    .long
                    .insert("@caption", vec![Node::Text(kind.into())]);
                // beamer's figure and table are a `center` environment
                // (beamerbaselocalstructure.sty)
                let mut inner = Vec::new();
                self.list(&e.body, &mut inner);
                let body = vec![
                    Node::ParBreak,
                    Node::Env {
                        kind: crate::tree::EnvKind::Center,
                        body: inner,
                    },
                ];
                match saved {
                    Some(s) => {
                        self.bm().long.insert("@caption", s);
                    }
                    None => {
                        self.bm().long.remove("@caption");
                    }
                }
                out.push(Node::Group(body));
            }
            _ => return false,
        }
        true
    }

    /// `\caption` in a beamer figure: *Figure:* text, unnumbered (SPEC §5.10.3).
    pub(crate) fn beamer_caption(&mut self, c: &Command, out: &mut Vec<Node>) -> bool {
        let Some(kind) = self
            .pkg
            .beamer
            .as_ref()
            .and_then(|b| b.long.get("@caption").cloned())
        else {
            return false;
        };
        let text = self.conv_arg(c.args.iter().rev().find(|x| x.shape == ArgShape::Brace));
        let mut v = vec![Node::ParBreak, Node::Font(FontDecl::Size(Size::Small))];
        let mut name = kind;
        // `\setbeamertemplate{caption}[numbered]`: `\insertcaptionname~\insertcaptionnumber`
        let numbered = self.pkg.beamer.as_ref().is_some_and(
            |b| matches!(b.templates.get("caption"), Some(Tpl::Pre(o)) if o == "numbered"),
        );
        if numbered {
            let counter = if crate::tree::plain_text(&name) == "Table" {
                "table"
            } else {
                "figure"
            };
            self.counters.step(counter);
            name.push(Node::Tie);
            name.push(Node::Text(self.counters.the(counter)));
        }
        let sep = self.template("caption label separator");
        if sep.is_empty() {
            name.push(Node::Text(":".into()));
            v.push(self.colored("caption name", name));
            v.push(Node::Space);
        } else {
            v.push(self.colored("caption name", name));
            v.extend(sep);
        }
        v.extend(text);
        v.push(Node::ParBreak);
        out.push(Node::Group(v));
        true
    }

    // ------------------------------------------------------------ colours and fonts

    /// A beamer colour resolved now (fg, bg).
    fn bcolor(&mut self, name: &str) -> (Option<Color>, Option<Color>) {
        let t = &self.settings.colors;
        match &self.pkg.beamer {
            Some(b) => b.styles.color(name, t),
            None => (None, None),
        }
    }

    /// An xcolor expression that names beamer colours as `name.fg`/`name.bg`
    /// (`alerted text.fg!40`): beamer defines those xcolor colours whenever the beamer
    /// colour is used (`\usebeamercolor`, `\alert`), so a document's TikZ fills can
    /// mix them. `None` outside beamer or when a part does not resolve.
    pub(crate) fn beamer_color_expr(&self, expr: &str) -> Option<Color> {
        let b = self.pkg.beamer.as_ref()?;
        let mut t = self.settings.colors.clone();
        for part in expr.split('!') {
            let part = part.trim();
            let (name, which) = if let Some(n) = part.strip_suffix(".fg") {
                (n, 0)
            } else if let Some(n) = part.strip_suffix(".bg") {
                (n, 1)
            } else {
                continue;
            };
            let (fg, bg) = b.styles.color(name, &self.settings.colors);
            if let Some(c) = if which == 0 { fg } else { bg } {
                t.define(part, c);
            }
        }
        t.eval(expr).ok()
    }

    fn bfont(&self, name: &str) -> Vec<FontDecl> {
        self.pkg
            .beamer
            .as_ref()
            .map(|b| b.styles.font(name))
            .unwrap_or_default()
    }

    /// `body` in the foreground colour (and font) of beamer element `el`.
    fn colored(&mut self, el: &str, body: Vec<Node>) -> Node {
        let mut v: Vec<Node> = Vec::new();
        if let (Some(f), _) = self.bcolor(el) {
            v.push(Node::Color(ColorDecl::Text(f)));
        }
        v.extend(self.bfont(el).into_iter().map(Node::Font));
        v.extend(body);
        Node::Group(v)
    }

    // ------------------------------------------------------------ themes

    /// `\useinnertheme[opts]{name}` (SPEC §5.10.5).
    fn inner_theme(&mut self, name: &str, opts: &str) {
        let shadow = opts.contains("shadow") && !opts.contains("shadow=false");
        let i = &mut self.bm().inner;
        match name {
            "default" => *i = Inner::default(),
            "circles" => {
                i.items = [ItemStyle::Circle; 3];
                i.enums = ItemStyle::Circle;
                i.toc = TocStyle::Circle;
            }
            "rectangles" => {
                i.items = [ItemStyle::Square; 3];
                i.enums = ItemStyle::Square;
                i.toc = TocStyle::Square;
            }
            "rounded" => {
                i.items = [ItemStyle::Ball; 3];
                i.enums = ItemStyle::Ball;
                i.toc = TocStyle::Ball;
                i.blocks = BlockStyle::Rounded { shadow };
                i.title_rounded = true;
                i.title_shadow = shadow;
            }
            "inmargin" => {}
            _ => {}
        }
    }

    /// `\useoutertheme[width=,height=,left|right]{sidebar}` (SPEC §5.10.5).
    fn sidebar_theme(&mut self) {
        let opts = self
            .bm()
            .theme_opts
            .get("beamerouterthemesidebar")
            .cloned()
            .unwrap_or_default();
        let mut width = "45pt".to_string();
        let mut height = "45pt".to_string();
        let mut right = false;
        for (k, v) in crate::keyval::pairs(&opts) {
            match k.trim() {
                "width" => width = v.trim().to_string(),
                "height" => height = v.trim().to_string(),
                "right" => right = true,
                "left" => right = false,
                _ => {}
            }
        }
        let w = Scaled::parse(&width).unwrap_or_else(|| Scaled::pt(45));
        let h = Scaled::parse(&height).unwrap_or_else(|| Scaled::pt(45));
        let half = Scaled::parse("0.5cm").unwrap_or_default();
        let st = self.bm();
        st.geom.left = half;
        st.geom.right = half;
        if right {
            st.geom.side_right = w;
        } else {
            st.geom.side_left = w;
        }
        let side = if right {
            "sidebar right"
        } else {
            "sidebar left"
        };
        st.templates
            .insert(side.into(), Tpl::Pre(format!("folio sidebar {}", w.0)));
        if h > Scaled::ZERO {
            st.templates.insert(
                "headline".into(),
                Tpl::Pre(format!("folio sidebar head {}", h.0)),
            );
            st.templates
                .insert("frametitle".into(), Tpl::Code(Vec::new()));
        }
    }

    fn sidebar_head(&mut self, w: &str, out: &mut Vec<Node>) {
        // the sidebar theme's head line: the frame title on the frame title
        // colour, centred in the head's height, and the logo square over the
        // sidebar
        let w = w.to_string();
        let (_, lbg) = self.bcolor("logo");
        let title = self
            .bm()
            .frame_cx
            .as_ref()
            .map(|c| c.title.clone())
            .unwrap_or_default();
        let mut t: Vec<Node> = Vec::new();
        if let (Some(f), _) = self.bcolor("frametitle") {
            t.push(Node::Color(ColorDecl::Text(f)));
        }
        t.extend(self.bfont("frametitle").into_iter().map(Node::Font));
        t.extend(title);
        let mut square = ColorBox::new(Vec::new());
        square.wd = Some(LengthExpr(w.clone()));
        square.ht = Some(LengthExpr(w.clone()));
        square.dp = Some(LengthExpr("0pt".into()));
        square.bg = lbg;
        let body = vec![
            Node::NoIndent,
            Node::Beamer(Box::new(BNode::ColorBox(Box::new(square)))),
            Node::HSpace {
                len: LengthExpr("0.3cm".into()),
                star: true,
            },
            Node::Box {
                kind: BoxKind::Raise(LengthExpr(format!(
                    "{}sp-0.7ex",
                    Scaled::parse(&w).map_or(0, |x| x.0 / 2)
                ))),
                body: t,
            },
        ];
        let cb = self.colorbox(
            &format!("wd=\\paperwidth,ht={w},dp=0pt"),
            "frametitle",
            body,
        );
        out.push(Node::NoIndent);
        out.push(Node::Beamer(Box::new(BNode::ColorBox(Box::new(cb)))));
    }

    fn sidebar_nav(&mut self, w: &str, out: &mut Vec<Node>) {
        let w = w.to_string();
        let mut v = vec![Node::VSpace {
            len: LengthExpr("1.5em".into()),
            star: true,
        }];
        let title = self.short("title");
        let author = self.short("author");
        for (el, t, skip) in [
            ("title in sidebar", title, "1.25em"),
            ("author in sidebar", author, "1.25em"),
        ] {
            if t.is_empty() {
                continue;
            }
            let mut g = vec![Node::Par(ParDecl::Centering)];
            g.extend(self.bfont(el).into_iter().map(Node::Font));
            if let (Some(f), _) = self.bcolor(el) {
                g.push(Node::Color(ColorDecl::Text(f)));
            }
            g.extend(t);
            g.push(Node::ParBreak);
            v.push(Node::Group(g));
            v.push(Node::VSpace {
                len: LengthExpr(skip.into()),
                star: false,
            });
        }
        v.push(Node::Beamer(Box::new(BNode::Nav(Nav::Vertical(
            LengthExpr(w),
        )))));
        out.extend(v);
    }

    /// `\setbeamertemplate{element}[option][args]` or `{element}{code}`.
    fn set_template(&mut self, c: &Command) {
        let el = self.arg_text(c.args.first()).unwrap_or_default();
        let el = el.trim().to_string();
        let opt = self
            .arg_text(c.args.get(1))
            .filter(|_| present(c.args.get(1)));
        let arg = self
            .arg_src(c.args.get(2))
            .filter(|_| present(c.args.get(2)));
        let code = c
            .args
            .get(3)
            .filter(|a| present(Some(a)))
            .and_then(Arg::nodes);
        let targets: Vec<String> = match el.as_str() {
            "items" => vec!["itemize items".into(), "enumerate items".into()],
            "sections/subsections in toc" => {
                vec!["section in toc".into(), "subsection in toc".into()]
            }
            _ => vec![el.clone()],
        };
        for el in targets {
            if let Some(ids) = code {
                if el == "navigation symbols" && ids.is_empty() {
                    self.bm().nav_off = true;
                }
                self.bm()
                    .templates
                    .insert(el.clone(), Tpl::Code(ids.to_vec()));
                continue;
            }
            let Some(o) = opt.clone() else { continue };
            let o = o.trim().to_string();
            if let Some(ids) = self.bm().named.get(&(el.clone(), o.clone())).cloned() {
                self.bm().templates.insert(el.clone(), Tpl::Code(ids));
                continue;
            }
            self.predefined(&el, &o, arg.as_deref().unwrap_or(""));
            self.bm().templates.insert(el.clone(), Tpl::Pre(o));
        }
    }

    /// The predefined template options folio implements natively.
    fn predefined(&mut self, el: &str, o: &str, arg: &str) {
        let item = match o {
            "triangle" | "default" => Some(ItemStyle::Triangle),
            "circle" => Some(ItemStyle::Circle),
            "ball" => Some(ItemStyle::Ball),
            "square" | "rectangle" => Some(ItemStyle::Square),
            "text" => Some(ItemStyle::Dot),
            _ => None,
        };
        let i = &mut self.bm().inner;
        match el {
            "itemize items" => {
                if let Some(s) = item {
                    i.items = [s; 3];
                }
            }
            "itemize item" => {
                if let Some(s) = item {
                    i.items[0] = s;
                }
            }
            "itemize subitem" => {
                if let Some(s) = item {
                    i.items[1] = s;
                }
            }
            "itemize subsubitem" => {
                if let Some(s) = item {
                    i.items[2] = s;
                }
            }
            "enumerate items" | "enumerate item" => {
                i.enums = match o {
                    "circle" => ItemStyle::Circle,
                    "ball" => ItemStyle::Ball,
                    "square" => ItemStyle::Square,
                    _ => ItemStyle::Default,
                };
            }
            "section in toc" => {
                i.toc = match o {
                    "circle" => TocStyle::Circle,
                    "ball" | "ball unnumbered" => TocStyle::Ball,
                    "square" | "square unnumbered" => TocStyle::Square,
                    "sections numbered" => TocStyle::Numbered,
                    _ => TocStyle::Default,
                };
            }
            "blocks" => {
                i.blocks = match o {
                    "rounded" => BlockStyle::Rounded {
                        shadow: arg.contains("shadow") && !arg.contains("shadow=false"),
                    },
                    _ => BlockStyle::Default,
                };
            }
            "title page" => {
                i.title_rounded = arg.contains("rounded=true");
                i.title_shadow = arg.contains("shadow=true");
            }
            "theorems" => i.theorems_numbered = o == "numbered",
            "caption" => i.captions_numbered = o == "numbered",
            _ => {}
        }
    }

    /// `\setbeamersize{text margin left=..,sidebar width left=..}`.
    fn beamer_size(&mut self, keys: &str) {
        for (k, v) in crate::keyval::pairs(keys) {
            let len = Scaled::parse(v.trim()).or_else(|| {
                // `1em`: of the class's normal size
                let em = v.trim().strip_suffix("em")?.trim().parse::<f64>().ok()?;
                let size = f64::from(crate::class::font_size(self.class.size, Size::Normal).0);
                Some(Scaled((em * size).round() as i32))
            });
            let Some(len) = len else { continue };
            let g = &mut self.bm().geom;
            match k.trim() {
                "text margin left" => g.left = len,
                "text margin right" => g.right = len,
                "sidebar width left" => g.side_left = len,
                "sidebar width right" => g.side_right = len,
                _ => {}
            }
        }
    }

    /// The material of template `el` for the slide being built.
    fn template(&mut self, el: &str) -> Vec<Node> {
        let Some(t) = self
            .pkg
            .beamer
            .as_ref()
            .and_then(|b| b.templates.get(el).cloned())
        else {
            return Vec::new();
        };
        if self.bm().depth > 8 {
            return Vec::new();
        }
        self.bm().depth += 1;
        let mut out = Vec::new();
        let added = self.bm().added.get(el).cloned();
        if let Some((pre, _)) = &added {
            self.list(pre, &mut out);
        }
        match t {
            Tpl::Code(ids) => self.list(&ids, &mut out),
            Tpl::Pre(o) => match (el, o.as_str()) {
                ("page number in head/foot", "totalframenumber") => {
                    let n = self.bm().frame;
                    out.push(Node::Text(format!("{n} / ")));
                    out.push(Node::Beamer(Box::new(BNode::Nav(Nav::TotalFrames))));
                }
                ("page number in head/foot", "framenumber" | "pagenumber") => {
                    let n = self.bm().frame;
                    out.push(Node::Text(n.to_string()));
                }
                ("footline", "frame number" | "page number") => {
                    let n = self.bm().frame;
                    let mut v = vec![Node::HFill(2)];
                    v.extend(self.bfont("footline").into_iter().map(Node::Font));
                    v.push(Node::Text(n.to_string()));
                    v.push(Node::HSpace {
                        len: LengthExpr("2mm".into()),
                        star: true,
                    });
                    out.push(Node::Group(v));
                }
                ("footline", "split" | "infolines") => {}
                (_, o) if o.starts_with("folio sidebar head ") => {
                    let h = o.trim_start_matches("folio sidebar head ");
                    let h = format!("{h}sp");
                    self.sidebar_head(&h, &mut out);
                }
                (_, o) if o.starts_with("folio sidebar ") => {
                    let w = o.trim_start_matches("folio sidebar ");
                    let w = format!("{w}sp");
                    self.sidebar_nav(&w, &mut out);
                }
                _ => {}
            },
        }
        if let Some((_, post)) = &added {
            self.list(post, &mut out);
        }
        self.bm().depth -= 1;
        out
    }

    // ------------------------------------------------------------ title data

    fn beamer_title(&mut self, name: &str, c: &Command) {
        let short = if present(c.args.first()) {
            Some(self.conv_arg(c.args.first()))
        } else {
            None
        };
        let key: &'static str = match name {
            "title" => "title",
            "subtitle" => "subtitle",
            "author" => "author",
            "institute" => "institute",
            _ => "date",
        };
        let ids = c
            .args
            .get(1)
            .and_then(Arg::nodes)
            .map(<[_]>::to_vec)
            .unwrap_or_default();
        let mut lazy = false;
        for a in c.args.iter().take(2) {
            for &id in a.nodes().unwrap_or(&[]) {
                self.ast.walk(id, |n| {
                    if self
                        .ast
                        .command_name(n)
                        .is_some_and(|x| x.starts_with("insert"))
                    {
                        lazy = true;
                    }
                });
            }
        }
        if lazy {
            self.bm().lazy.insert(key, c.clone());
        }
        // `\and` separates authors (and institutes)
        let mut parts: Vec<Vec<NodeId>> = Vec::new();
        let mut cur = Vec::new();
        for id in &ids {
            if self.ast.command_name(*id) == Some("and") {
                parts.push(std::mem::take(&mut cur));
            } else {
                cur.push(*id);
            }
        }
        parts.push(cur);
        let parts: Vec<Vec<Node>> = parts
            .into_iter()
            .map(|p| {
                let mut o = Vec::new();
                self.list(&p, &mut o);
                o
            })
            .collect();
        // the long form: parts joined by a quad-like space (beamer's \and is \quad)
        let mut long = Vec::new();
        for (i, p) in parts.iter().enumerate() {
            if i > 0 && key == "institute" {
                // institutes are set one under the other
                long.push(Node::ParBreak);
                long.push(Node::VSkip {
                    len: LengthExpr("1ex".into()),
                    add: false,
                });
            } else if i > 0 {
                long.push(Node::Kern(LengthExpr("1em".into())));
            }
            long.extend(p.iter().cloned());
        }
        // the short form: given, else the parts joined by `, `, without \inst marks
        let sh = short.unwrap_or_else(|| {
            let mut v = Vec::new();
            for (i, p) in parts.iter().enumerate() {
                if i > 0 {
                    v.push(Node::Text(", ".into()));
                }
                v.extend(p.iter().filter(|n| !is_sup(n)).cloned());
            }
            strip_breaks(v)
        });
        match key {
            "title" => self.title.title = Some(long.clone()),
            "author" => self.title.authors = parts.clone(),
            "date" => self.title.date = Some(long.clone()),
            _ => {}
        }
        let st = self.bm();
        st.long.insert(key, long);
        st.short.insert(key, sh);
    }

    /// Title data that uses inserts (`\title{\insertlecture}`) is built again when it
    /// is used, as beamer expands it then.
    fn refresh_title(&mut self, k: &str) {
        let Some(c) = self
            .pkg
            .beamer
            .as_ref()
            .and_then(|b| b.lazy.get(k).cloned())
        else {
            return;
        };
        if self.bm().depth > 4 {
            return;
        }
        self.bm().depth += 1;
        let name = self.ast.str(c.name).to_string();
        self.beamer_title(&name, &c);
        self.bm().depth -= 1;
    }

    fn long(&mut self, k: &str) -> Vec<Node> {
        self.refresh_title(k);
        self.pkg
            .beamer
            .as_ref()
            .and_then(|b| b.long.get(k).cloned())
            .unwrap_or_default()
    }

    fn short(&mut self, k: &str) -> Vec<Node> {
        self.refresh_title(k);
        self.pkg
            .beamer
            .as_ref()
            .and_then(|b| b.short.get(k).cloned())
            .unwrap_or_default()
    }

    /// `\titlepage`: the inner theme's title page (SPEC §5.10.3).
    fn title_page(&mut self, out: &mut Vec<Node>) {
        if let Some(Tpl::Code(_)) = self.bm().templates.get("title page") {
            out.extend(self.template("title page"));
            return;
        }
        let rounded = self.bm().inner.title_rounded;
        let shadow = self.bm().inner.title_shadow;
        let date = self.title.date.clone().unwrap_or_else(|| {
            vec![Node::Text(crate::build::today(
                &self.language,
                self.settings.today,
            ))]
        });
        // \vbox{}\vfill, then the centred boxes
        let mut v = vec![
            Node::Box {
                kind: BoxKind::VBox {
                    top: false,
                    to: None,
                },
                body: Vec::new(),
            },
            Node::VFill,
            Node::Par(ParDecl::Centering),
        ];
        let boxed = |b: &mut Self, el: &str, body: Vec<Node>, out: &mut Vec<Node>, rnd: bool| {
            let mut inner: Vec<Node> = b.bfont(el).into_iter().map(Node::Font).collect();
            inner.extend(body);
            inner.push(Node::ParBreak);
            let colsep = if rnd { "-4bp" } else { "0pt" };
            let mut cb = b.colorbox(&format!("sep=8pt,center,colsep*={colsep}"), el, inner);
            cb.round = [rnd && cb.bg.is_some(); 2];
            if rnd && cb.bg.is_some() {
                cb.ext = LengthExpr("4bp".into());
            }
            cb.shadow = rnd && shadow && cb.bg.is_some();
            out.push(Node::NoIndent);
            out.push(Node::Beamer(Box::new(BNode::ColorBox(Box::new(cb)))));
            out.push(Node::ParBreak);
        };
        let mut title = self.long("title");
        let sub = self.long("subtitle");
        if !sub.is_empty() {
            title.push(Node::ParBreak);
            title.push(Node::VSkip {
                len: LengthExpr("0.25em".into()),
                add: false,
            });
            let mut sub = sub;
            sub.push(Node::ParBreak);
            let s = self.colored("subtitle", sub);
            title.push(s);
        }
        boxed(self, "title", title, &mut v, rounded);
        v.push(Node::VSkip {
            len: LengthExpr("1em".into()),
            add: false,
        });
        let author = self.long("author");
        if !author.is_empty() {
            boxed(self, "author", author, &mut v, false);
        }
        let inst = self.long("institute");
        if !inst.is_empty() {
            boxed(self, "institute", inst, &mut v, false);
        }
        boxed(self, "date", date, &mut v, false);
        v.push(Node::VSkip {
            len: LengthExpr("0.5em".into()),
            add: false,
        });
        let tg = self.long("titlegraphic");
        if !tg.is_empty() {
            let mut g = tg;
            g.push(Node::ParBreak);
            v.push(self.colored("titlegraphic", g));
        }
        v.push(Node::ParBreak);
        v.push(Node::VFill);
        out.push(Node::Group(v));
    }

    // ------------------------------------------------------------ frames

    /// One frame: its slides (SPEC §5.10.2). `args` are the frame's overlay
    /// specification, the two optional arguments and the title and subtitle.
    #[allow(clippy::too_many_lines)]
    fn frame(&mut self, args: &[Arg], body: &[NodeId], out: &mut Vec<Node>) {
        let mode = self.bm().mode;
        let frame_spec = self.spec_of(args.first());
        if let Some(s) = &frame_spec {
            if s.mode_only() && !Overlay::new(1, mode).eval(s).on {
                return;
            }
        }
        // the optional arguments: `[<+->]` (default overlay) or options
        let mut default = self.bm().default_spec.clone();
        let mut opts = String::new();
        for a in args.iter().skip(1).take(2) {
            if !present(Some(a)) {
                continue;
            }
            let t = self.arg_src(Some(a)).unwrap_or_default();
            let t = t.trim();
            if let Some(s) = t.strip_prefix('<').and_then(|s| s.strip_suffix('>')) {
                default = Some(s.to_string());
            } else {
                if !opts.is_empty() {
                    opts.push(',');
                }
                opts.push_str(t);
            }
        }
        let mut valign = if self.settings.names.contains_key("@beamer@t") {
            't'
        } else {
            'c'
        };
        let title_frame = std::mem::take(&mut self.bm().title_frame);
        let mut plain = title_frame && self.bm().title_frame_plain;
        let mut shrink = false;
        let mut breaks = false;
        let mut numbered = !plain;
        let mut label = None;
        let mut standout = false;
        for (k, v) in crate::keyval::pairs(&opts) {
            match k.trim() {
                "t" => valign = 't',
                "c" => valign = 'c',
                "b" => valign = 'b',
                "s" => valign = 's',
                "plain" => plain = true,
                "shrink" | "squeeze" => shrink = true,
                "allowframebreaks" => breaks = true,
                "noframenumbering" => numbered = false,
                "label" => label = Some(v.trim().to_string()),
                // metropolis' `standout` frames: plain, unnumbered, vertically
                // centred, on the `palette primary` background in its foreground
                // colour and the `standout` font, centred (SPEC §5.10)
                "standout" => {
                    plain = true;
                    standout = true;
                    numbered = false;
                    valign = 'c';
                }
                _ => {}
            }
        }
        if let Some(l) = label {
            let mut a = args.to_vec();
            if let Some(f) = a.first_mut() {
                f.value = ArgValue::Absent;
            }
            self.bm().frames_by_label.insert(l, (a, body.to_vec()));
        }
        if numbered {
            self.bm().frame += 1;
        }
        let frame_no = self.bm().frame;
        let saved = self.counters.clone();
        let mut slide = 1u32;
        loop {
            if slide > 1 {
                self.counters = saved.clone();
            }
            let mut ov = Overlay::new(slide, mode);
            let on = frame_spec.as_ref().is_none_or(|s| ov.eval(s).on);
            let cx = FrameCx {
                ov,
                onslide: false,
                default: default.clone(),
                list_defaults: Vec::new(),
                title: Vec::new(),
                subtitle: Vec::new(),
                notes: Vec::new(),
            };
            let quiet = if slide > 1 {
                Some(std::mem::take(&mut *self.sink))
            } else {
                None
            };
            self.bm().frame_cx = Some(cx);
            if let Some(a) = args.get(3) {
                if present(Some(a)) {
                    let t = self.conv_arg(Some(a));
                    if let Some(cx) = self.bm().frame_cx.as_mut() {
                        cx.title = t;
                    }
                }
            }
            if let Some(a) = args.get(4) {
                if present(Some(a)) {
                    let t = self.conv_arg(Some(a));
                    if let Some(cx) = self.bm().frame_cx.as_mut() {
                        cx.subtitle = t;
                    }
                }
            }
            let anchor = format!("frame.{frame_no}.{slide}");
            let mut nodes = vec![Node::Anchor(anchor.clone())];
            if slide == 1 {
                nodes.push(Node::Anchor(format!("frame.{frame_no}")));
            }
            self.list(body, &mut nodes);
            if title_frame {
                self.title_page(&mut nodes);
            }
            if standout {
                let mut g = vec![Node::Par(ParDecl::Centering)];
                if let (Some(fg), _) = self.bcolor("palette primary") {
                    g.push(Node::Color(ColorDecl::Text(fg)));
                }
                g.extend(self.bfont("standout").into_iter().map(Node::Font));
                g.append(&mut nodes);
                nodes = vec![Node::Group(g)];
            }
            if self.bm().frame_cx.as_ref().is_some_and(|c| c.onslide) {
                nodes.push(Node::Beamer(Box::new(BNode::Cover(None))));
            }
            // templates are built after the body: \frametitle may come anywhere in it
            let st = self.bm();
            let geom = st.geom;
            let title_nodes = if st.frame_cx.as_ref().is_some_and(|c| !c.title.is_empty()) {
                self.template("frametitle")
            } else {
                Vec::new()
            };
            let (head, foot, side_left, side_right) = if plain {
                (Vec::new(), Vec::new(), Vec::new(), Vec::new())
            } else {
                (
                    self.template("headline"),
                    self.template("footline"),
                    self.template("sidebar left"),
                    self.template("sidebar right"),
                )
            };
            let mut background = self.template("background canvas");
            background.extend(self.template("background"));
            if let Some(ids) = self.bm().background.clone() {
                self.list(&ids, &mut background);
            }
            let canvas = if standout {
                // `bg=palette primary.bg` (metropolis' palettes have one)
                self.bcolor("palette primary")
                    .1
                    .or(self.bcolor("background canvas").1)
            } else {
                self.bcolor("background canvas").1
            };
            if let Some(q) = quiet {
                *self.sink = q;
            }
            let cx = self.bm().frame_cx.take();
            let max = cx.as_ref().map_or(1, |c| c.ov.max);
            let notes = cx.map(|c| c.notes).unwrap_or_default();
            if on {
                let sl = Box::new(Slide {
                    frame: frame_no,
                    slide,
                    title: title_nodes,
                    body: nodes,
                    head,
                    foot,
                    side_left,
                    side_right,
                    background,
                    valign,
                    plain,
                    canvas,
                    anchor,
                    shrink,
                    breaks,
                    geom,
                    nav: self.bm().cur,
                });
                out.push(Node::Beamer(Box::new(BNode::Slide(sl.clone()))));
                if !notes.is_empty() {
                    let page = self.note_page(&sl, notes);
                    out.push(page);
                }
                self.bm().last_slide = Some(sl);
            }
            if slide >= max || slide >= 400 {
                break;
            }
            slide += 1;
        }
        // the navigation: the frame is in the current (sub)section
        let (s, ss) = self.bm().cur;
        if numbered {
            let st = self.bm();
            if let Some(si) = s {
                if let Some(sec) = st.sections.get_mut(si) {
                    match ss.and_then(|k| sec.subsections.get_mut(k)) {
                        Some(sub) => sub.frames.push(frame_no),
                        None => sec.frames.push(frame_no),
                    }
                }
            }
        }
    }

    /// A note page (`show notes`, beamer's `note page` template): the short title and
    /// the date, a quarter-size copy of the slide's title and body at the right, then
    /// the notes (SPEC §5.10.7).
    fn note_page(&mut self, sl: &Slide, notes: Vec<Node>) -> Node {
        let mut head = vec![Node::NoIndent, Node::Font(FontDecl::Size(Size::Script))];
        let (y, m, d) = self.settings.today;
        head.push(Node::Text(format!("{y}-{m:02}-{d:02}")));
        head.push(Node::Space);
        head.extend(self.short("title"));
        head.push(Node::HFill(2));
        let mut thumb = vec![Node::Par(ParDecl::RaggedRight)];
        if !sl.title.is_empty() {
            thumb.extend(sl.title.iter().cloned());
            thumb.push(Node::ParBreak);
        }
        thumb.extend(
            sl.body
                .iter()
                .filter(|n| !matches!(n, Node::Anchor(_)))
                .cloned(),
        );
        head.push(Node::Box {
            kind: BoxKind::Scale(250, 250),
            body: vec![Node::Box {
                kind: BoxKind::Par {
                    width: LengthExpr("\\paperwidth".into()),
                    pos: 't',
                    minipage: true,
                },
                body: thumb,
            }],
        });
        let mut body = vec![Node::Group(head), Node::ParBreak];
        body.push(Node::VSkip {
            len: LengthExpr("0.25em".into()),
            add: false,
        });
        body.push(Node::Group(
            std::iter::once(Node::Font(FontDecl::Size(Size::Small)))
                .chain(notes)
                .collect(),
        ));
        let mut page = sl.clone();
        page.title = Vec::new();
        page.body = body;
        page.plain = true;
        page.valign = 't';
        page.background = Vec::new();
        page.anchor = format!("{}.note", sl.anchor);
        page.canvas = None;
        Node::Beamer(Box::new(BNode::Slide(Box::new(page))))
    }

    /// beamerarticle's frame title: `\paragraph*{title}\ \par`.
    fn article_frametitle(&mut self, t: Vec<Node>, out: &mut Vec<Node>) {
        let plain = crate::tree::plain_text(&t);
        let anchor = self.new_anchor();
        out.push(Node::Heading(Box::new(crate::tree::Heading {
            level: 4,
            number: None,
            title: t,
            mark: plain,
            anchor,
            appendix: false,
            star: false,
        })));
        out.push(Node::ControlSpace);
        out.push(Node::ParBreak);
    }

    /// Material shown or covered (block environments with a specification).
    fn covered(&mut self, on: bool, body: Vec<Node>, out: &mut Vec<Node>) {
        if on {
            out.extend(body);
        } else {
            let cov = self.bm().cover;
            out.push(Node::Beamer(Box::new(BNode::Cover(Some(cov)))));
            out.extend(body);
            out.push(Node::Beamer(Box::new(BNode::Cover(None))));
        }
    }

    // ------------------------------------------------------------ local structure

    /// A block (`block`, `alertblock`, `exampleblock`, theorems): beamer's `block begin`
    /// and `block end` templates, two colour boxes (title, body) of the inner theme's
    /// shape (SPEC §5.10.3).
    fn block(&mut self, kind: &str, title: Vec<Node>, body: Vec<Node>) -> Node {
        if self.bm().article {
            // beamerarticle's `block begin`: the title in bold (alerted: bold italic,
            // example: italic) on its own line
            let mut t = match kind {
                " example" => vec![Node::Font(FontDecl::Shape(FShape::Italic))],
                " alerted" => vec![
                    Node::Font(FontDecl::Series(Series::Bold)),
                    Node::Font(FontDecl::Shape(FShape::Italic)),
                ],
                _ => vec![Node::Font(FontDecl::Series(Series::Bold))],
            };
            t.extend(title);
            let med = || Node::VSkip {
                len: LengthExpr("6pt plus 2pt minus 2pt".into()),
                add: false,
            };
            let mut v = vec![
                Node::ParBreak,
                med(),
                Node::NoIndent,
                Node::Group(t),
                Node::ParBreak,
                Node::NoIndent,
            ];
            v.extend(body);
            v.push(Node::ParBreak);
            v.push(med());
            return Node::Group(v);
        }
        let tname = format!("block title{kind}");
        let bname = format!("block body{kind}");
        let (tfg, tbg) = self.bcolor(&tname);
        let (bfg, bbg) = self.bcolor(&bname);
        let style = self.bm().inner.blocks;
        let l = |s: &str| LengthExpr(s.to_string());
        let mut t: Vec<Node> = self.bfont(&tname).into_iter().map(Node::Font).collect();
        t.extend(title.iter().cloned());
        let mut b: Vec<Node> = self.bfont(&bname).into_iter().map(Node::Font).collect();
        let mut v = vec![
            Node::ParBreak,
            Node::Par(ParDecl::RaggedRight),
            Node::VSkip {
                len: l("6pt plus 2pt minus 2pt"),
                add: false,
            },
        ];
        let mut tb = ColorBox::new(t);
        tb.fg = tfg;
        tb.bg = tbg;
        let mut bb = ColorBox::new(Vec::new());
        bb.fg = bfg;
        bb.bg = bbg;
        bb.vbox_top = true;
        match style {
            BlockStyle::Default => {
                tb.colsep = l("0.75ex");
                bb.colsep = l("0.75ex");
                b.push(Node::VSkip {
                    len: l(if bbg.is_some() { "-0.75ex" } else { "-0.25ex" }),
                    add: false,
                });
                b.extend(body);
                b.push(Node::ParBreak);
                b.push(Node::VSkip {
                    len: l("3pt plus 1pt minus 1pt"),
                    add: false,
                });
                bb.body = b;
                v.push(Node::Beamer(Box::new(BNode::NoInterline)));
                v.push(Node::Beamer(Box::new(BNode::ColorBox(Box::new(tb)))));
                v.push(Node::ParBreak);
                if tbg.is_some() && bbg.is_some() {
                    v.push(Node::Beamer(Box::new(BNode::NoInterline)));
                    v.push(Node::VSkip {
                        len: l("-0.5pt"),
                        add: false,
                    });
                }
                v.push(Node::Beamer(Box::new(BNode::ColorBox(Box::new(bb)))));
            }
            BlockStyle::Rounded { shadow } => {
                // beamerboxesrounded: 4bp beyond the text on both sides, rounded corners
                let has_title = !title.is_empty();
                v.push(Node::VSkip {
                    len: l("4bp"),
                    add: false,
                });
                tb.ext = l("4bp");
                bb.ext = l("4bp");
                tb.round = [true, false];
                bb.round = [!has_title, true];
                tb.pad = [l("2bp"), l("1.5pt")];
                bb.pad = [l("2pt"), l("4bp")];
                tb.shadow = shadow;
                bb.shadow = shadow;
                b.push(Node::VSkip {
                    len: l("-1ex"),
                    add: false,
                });
                b.extend(body);
                b.push(Node::ParBreak);
                bb.body = b;
                if bbg.is_none() && tbg.is_none() {
                    bb.round = [false; 2];
                    tb.round = [false; 2];
                }
                if has_title {
                    v.push(Node::Beamer(Box::new(BNode::ColorBox(Box::new(tb)))));
                    v.push(Node::ParBreak);
                    v.push(Node::Beamer(Box::new(BNode::NoInterline)));
                }
                v.push(Node::Beamer(Box::new(BNode::ColorBox(Box::new(bb)))));
            }
        }
        v.push(Node::ParBreak);
        v.push(Node::VSkip {
            len: l("3pt plus 1pt minus 1pt"),
            add: false,
        });
        Node::Group(v)
    }

    /// `\begin{columns}[opts] \begin{column}{w} .. \end{columns}` (also `\column{w}`
    /// commands): minipages side by side, separated by `\hfill` (SPEC §5.10.3).
    fn columns(&mut self, e: &Environment, out: &mut Vec<Node>) {
        let opts = self.arg_src(e.args.first()).unwrap_or_default();
        let mut pos = if self.settings.names.contains_key("@beamer@t") {
            't'
        } else {
            'c'
        };
        let mut only_text = false;
        let mut total: Option<String> = None;
        for (k, v) in crate::keyval::pairs(&opts) {
            match k.trim() {
                "t" | "T" => pos = 't',
                "b" => pos = 'b',
                "c" => pos = 'c',
                "onlytextwidth" => only_text = true,
                "totalwidth" => total = Some(v.trim().to_string()),
                _ => {}
            }
        }
        // the columns: `column` environments, or the material after each `\column`
        let mut cols: Vec<(char, String, Vec<Node>)> = Vec::new();
        let mut pending: Option<(char, String, Vec<NodeId>)> = None;
        let body = e.body.clone();
        let flush = |b: &mut Self,
                     p: &mut Option<(char, String, Vec<NodeId>)>,
                     cols: &mut Vec<(char, String, Vec<Node>)>| {
            if let Some((ps, w, ids)) = p.take() {
                let mut n = vec![Node::Par(ParDecl::RaggedRight)];
                b.list(&ids, &mut n);
                cols.push((ps, w, n));
            }
        };
        for id in body {
            match self.ast.kind(id) {
                folio_syntax::NodeKind::Environment(ce) if self.ast.str(ce.name) == "column" => {
                    flush(self, &mut pending, &mut cols);
                    let ce = (**ce).clone();
                    let p = self
                        .arg_text(ce.args.first())
                        .and_then(|s| s.chars().next());
                    let w = self.arg_src(ce.args.get(1)).unwrap_or_default();
                    let mut n = vec![Node::Par(ParDecl::RaggedRight)];
                    self.list(&ce.body, &mut n);
                    cols.push((p.unwrap_or(pos), w, n));
                }
                folio_syntax::NodeKind::Command(cc) if self.ast.str(cc.name) == "column" => {
                    flush(self, &mut pending, &mut cols);
                    let cc = (**cc).clone();
                    let p = self
                        .arg_text(cc.args.first())
                        .and_then(|s| s.chars().next());
                    let w = self.arg_src(cc.args.get(1)).unwrap_or_default();
                    pending = Some((p.unwrap_or(pos), w, Vec::new()));
                }
                _ => {
                    if let Some(p) = pending.as_mut() {
                        p.2.push(id);
                    }
                }
            }
        }
        flush(self, &mut pending, &mut cols);
        let mut row = vec![Node::NoIndent];
        let (lm, rm) = {
            let g = self.bm().geom;
            (g.left, g.right)
        };
        let width = match total {
            Some(t) => Some(t),
            None if only_text => Some("\\textwidth".to_string()),
            None => None,
        };
        let mut inner = Vec::new();
        if width.is_none() {
            inner.push(Node::HFill(2));
        }
        for (p, w, n) in cols {
            inner.push(Node::Box {
                kind: BoxKind::Par {
                    width: LengthExpr(w),
                    pos: if p == 'T' { 't' } else { p },
                    minipage: true,
                },
                body: n,
            });
            inner.push(Node::HFill(2));
        }
        if width.is_some() {
            inner.pop();
        }
        if let Some(w) = width {
            row.push(Node::Box {
                kind: BoxKind::Make {
                    width: Some(LengthExpr(w)),
                    pos: 's',
                },
                body: inner,
            });
        } else {
            row.push(Node::HSpace {
                len: LengthExpr(format!("-{}sp", lm.0)),
                star: true,
            });
            row.push(Node::Box {
                kind: BoxKind::Make {
                    width: Some(LengthExpr(format!("\\textwidth+{}sp", lm.0 + rm.0))),
                    pos: 's',
                },
                body: inner,
            });
        }
        out.push(Node::ParBreak);
        out.push(Node::Group(row));
        out.push(Node::ParBreak);
    }

    /// The overlay specification of an `\item` (explicit, or the list's or frame's
    /// default) for the slide being built: shown, and alerted.
    pub(crate) fn beamer_item_spec(&mut self, c: &Command) -> Option<(bool, bool)> {
        self.pkg.beamer.as_ref()?.frame_cx.as_ref()?;
        let explicit = c
            .args
            .iter()
            .find(|a| a.shape == ArgShape::Delimited('<', '>') && present(Some(a)))
            .and_then(|a| self.arg_src(Some(a)));
        let cx = self.bm().frame_cx.as_ref()?;
        let text = explicit.or_else(|| {
            cx.list_defaults
                .last()
                .cloned()
                .flatten()
                .or_else(|| cx.default.clone())
        })?;
        let spec = Spec::parse(&text)?;
        let ev = self.eval_spec(&spec);
        let alert = ev.actions.iter().any(|(a, on)| a == "alert" && *on);
        Some((ev.on, alert))
    }

    /// `body` alerted (`\item<alert@2>`).
    pub(crate) fn beamer_alerted(&mut self, body: Vec<Node>) -> Node {
        self.colored("alerted text", body)
    }

    /// How covered material is shown now (`\setbeamercovered`).
    pub(crate) fn beamer_cover(&mut self) -> Cover {
        self.bm().cover
    }

    /// An overlay command around `\item`s (`\uncover<5->{\item ..}`); `None` if `id` is
    /// no such wrapper.
    pub(crate) fn beamer_item_wrapper(&mut self, id: NodeId) -> Option<Wrapped> {
        let folio_syntax::NodeKind::Command(c) = self.ast.kind(id) else {
            return None;
        };
        let name = self.ast.str(c.name);
        let (spec_i, body_i) = match name {
            "uncover" | "visible" | "invisible" | "only" => (0, 1),
            _ => return None,
        };
        let ids = c.args.get(body_i).and_then(Arg::nodes)?.to_vec();
        if !ids
            .iter()
            .any(|&i| self.ast.command_name(i) == Some("item"))
        {
            return None;
        }
        let name = name.to_string();
        let c = (**c).clone();
        let mut ev = self.eval_arg(c.args.get(spec_i));
        if name == "invisible" {
            ev.on = !ev.on;
        }
        if ev.on {
            return Some(Wrapped::Shown(ids, None));
        }
        Some(match name.as_str() {
            "only" => Wrapped::Omitted,
            "uncover" => Wrapped::Shown(ids, Some(self.bm().cover)),
            _ => Wrapped::Shown(ids, Some(Cover::Invisible)),
        })
    }

    /// The overlay specifications in the raw text of an opaque environment
    /// (`\only<2->`, `\pause`, `\uncover<+->` in a `tikzpicture`).
    fn beamer_scan_raw(&mut self, e: &Environment) {
        if self
            .pkg
            .beamer
            .as_ref()
            .is_none_or(|b| b.frame_cx.is_none())
        {
            return;
        }
        let text: String = e
            .body
            .iter()
            .map(|&b| match self.ast.kind(b) {
                folio_syntax::NodeKind::VerbatimText(t) => self.s(*t).to_string(),
                _ => folio_syntax::print_nodes(self.ast, &[b]),
            })
            .collect();
        let cmds = [
            "only",
            "uncover",
            "onslide",
            "visible",
            "invisible",
            "alt",
            "temporal",
            "pause",
            "alert",
        ];
        let mut rest = text.as_str();
        while let Some(i) = rest.find('\\') {
            rest = &rest[i + 1..];
            let n: String = rest.chars().take_while(char::is_ascii_alphabetic).collect();
            if !cmds.contains(&n.as_str()) {
                continue;
            }
            let after = rest[n.len()..].trim_start_matches(['+', '*', ' ']);
            if n == "pause" {
                if let Some(cx) = self.bm().frame_cx.as_mut() {
                    cx.ov.pause(None);
                }
                continue;
            }
            if let Some(body) = after.strip_prefix('<').and_then(|t| t.split_once('>')) {
                if let Some(sp) = Spec::parse(body.0) {
                    self.eval_spec(&sp);
                }
            }
        }
    }

    /// The overlay specifications in a formula (SPEC §5.10.2): evaluated in order, so
    /// that they count slides and step `beamerpauses`; the formula itself shows its
    /// material on every slide.
    pub(crate) fn beamer_scan_math(&mut self, ids: &[NodeId]) {
        if self
            .pkg
            .beamer
            .as_ref()
            .is_none_or(|b| b.frame_cx.is_none())
        {
            return;
        }
        let mut specs = Vec::new();
        for &id in ids {
            self.ast.walk(id, |n| {
                if let folio_syntax::NodeKind::Command(c) = self.ast.kind(n) {
                    if let Some(a) = c.args.iter().find(|a| ov_spec(Some(a)) && present(Some(a))) {
                        specs.push(Some(a.clone()));
                    } else if self.ast.str(c.name) == "pause" {
                        specs.push(None);
                    }
                }
            });
        }
        for a in specs {
            match a {
                None => {
                    if let Some(cx) = self.bm().frame_cx.as_mut() {
                        cx.ov.pause(None);
                    }
                }
                Some(a) => {
                    self.eval_arg(Some(&a));
                }
            }
        }
    }

    /// The font of a nested list's items (`itemize/enumerate subbody`), outside article
    /// mode.
    pub(crate) fn beamer_subbody_font(&mut self, depth: u8) -> Option<Vec<Node>> {
        if depth < 2 || self.pkg.beamer.as_ref().is_none_or(|b| b.article) {
            return None;
        }
        let el = if depth == 2 {
            "itemize/enumerate subbody"
        } else {
            "itemize/enumerate subsubbody"
        };
        Some(self.bfont(el).into_iter().map(Node::Font).collect())
    }

    /// The colour beamer's lists set for their bodies (`itemize/enumerate body`, else
    /// the text colour), outside article mode.
    pub(crate) fn beamer_list_color(&mut self) -> Option<Color> {
        if self
            .pkg
            .beamer
            .as_ref()
            .is_none_or(|b| b.article || b.frame_cx.is_none())
        {
            return None;
        }
        let (f, _) = self.bcolor("itemize/enumerate body");
        let (n, _) = self.bcolor("normal text");
        Some(f.or(n).unwrap_or(Color::BLACK))
    }

    /// A list starts (`[<+->]` default specification) or ends.
    pub(crate) fn beamer_list(&mut self, spec: Option<String>, open: bool) {
        if let Some(cx) = self.pkg.beamer.as_mut().and_then(|b| b.frame_cx.as_mut()) {
            if open {
                cx.list_defaults.push(spec);
            } else {
                cx.list_defaults.pop();
            }
        }
    }

    /// The item label of beamer's inner theme for a list of `kind` at `depth`, or
    /// `None` outside beamer.
    pub(crate) fn beamer_item_label(
        &mut self,
        kind: ListKind,
        depth: u8,
        number: Option<String>,
    ) -> Option<Vec<Node>> {
        let b = self.pkg.beamer.as_ref()?;
        if b.article {
            return None;
        }
        let inner = b.inner.clone();
        let lvl = usize::from(depth.clamp(1, 3) - 1);
        let names = ["item", "subitem", "subsubitem"];
        let code = ["itemize item", "itemize subitem", "itemize subsubitem"]
            .get(lvl)
            .and_then(
                |el| match b.templates.get(*el).or(b.templates.get("itemize items")) {
                    Some(Tpl::Code(ids)) => Some(ids.clone()),
                    _ => None,
                },
            );
        match kind {
            ListKind::Itemize if code.is_some() => {
                let el = format!("itemize {}", names[lvl]);
                let (fg, _) = self.bcolor(&el);
                let mut v: Vec<Node> = self.bfont(&el).into_iter().map(Node::Font).collect();
                if let Some(f) = fg {
                    v.push(Node::Color(ColorDecl::Text(f)));
                }
                self.list(&code.unwrap_or_default(), &mut v);
                Some(vec![Node::Group(v)])
            }
            ListKind::Itemize => {
                let style = inner.items[lvl];
                let el = format!("itemize {}", names[lvl]);
                let (fg, _) = self.bcolor(&el);
                let col = fg.unwrap_or(Color::BLACK);
                let font = self.bfont(&el);
                let mut v: Vec<Node> = font.into_iter().map(Node::Font).collect();
                v.push(Node::Color(ColorDecl::Text(col)));
                match style {
                    ItemStyle::Triangle | ItemStyle::Default => {
                        let raise = if lvl == 0 { "1.25pt" } else { "1.5pt" };
                        v.push(Node::Box {
                            kind: BoxKind::Raise(LengthExpr(raise.into())),
                            body: vec![Node::Symbol {
                                font: "msam",
                                code: 0x49,
                            }],
                        });
                    }
                    ItemStyle::Dot => v.push(Node::Text("•".into())),
                    s => {
                        let (shape, size, raise) = match (s, lvl) {
                            (ItemStyle::Circle, 0) => (Shape::Circle, "4.4pt", "1.2pt"),
                            (ItemStyle::Circle, _) => (Shape::Circle, "3.6pt", "1.2pt"),
                            (ItemStyle::Ball, 0) => (Shape::Ball, "5pt", "0.6pt"),
                            (ItemStyle::Ball, _) => (Shape::Ball, "4pt", "0.8pt"),
                            (_, 0) => (Shape::Square, "4pt", "1pt"),
                            _ => (Shape::Square, "3.5pt", "1pt"),
                        };
                        v.push(Node::Beamer(Box::new(BNode::Mark(Mark {
                            shape,
                            size: Scaled::parse(size).unwrap_or_default(),
                            raise: Scaled::parse(raise).unwrap_or_default(),
                            color: col,
                            text: Vec::new(),
                        }))));
                    }
                }
                Some(vec![Node::Group(v)])
            }
            ListKind::Enumerate => {
                let n = number?;
                let el = format!("enumerate {}", names[lvl]);
                let (fg, _) = self.bcolor(&el);
                let col = fg.unwrap_or(Color::BLACK);
                let mut v: Vec<Node> = self.bfont(&el).into_iter().map(Node::Font).collect();
                match inner.enums {
                    ItemStyle::Ball | ItemStyle::Circle | ItemStyle::Square if lvl == 0 => {
                        let shape = match inner.enums {
                            ItemStyle::Ball => Shape::Ball,
                            ItemStyle::Circle => Shape::Circle,
                            _ => Shape::Square,
                        };
                        v.push(Node::Beamer(Box::new(BNode::Mark(Mark {
                            shape,
                            size: Scaled::parse("12pt").unwrap_or_default(),
                            raise: Scaled::parse("-3.5pt").unwrap_or_default(),
                            color: col,
                            text: vec![
                                Node::Font(FontDecl::Size(Size::Tiny)),
                                Node::Text(n.trim_end_matches('.').to_string()),
                            ],
                        }))));
                    }
                    _ => {
                        v.push(Node::Color(ColorDecl::Text(col)));
                        v.push(Node::Text(n));
                    }
                }
                Some(vec![Node::Group(v)])
            }
            ListKind::Description => None,
        }
    }

    // ------------------------------------------------------------ boxes

    fn colorbox(&mut self, opts: &str, col: &str, body: Vec<Node>) -> ColorBox {
        let (fg, bg) = self.bcolor(col);
        let mut b = ColorBox::new(body);
        b.fg = fg;
        b.bg = bg;
        let mut ignore_bg = false;
        let fills = |s: &str| s.contains("fil");
        let nat = |s: &str| -> LengthExpr {
            LengthExpr(s.split("plus").next().unwrap_or("0pt").trim().to_string())
        };
        let (mut lfill, mut rfill) = (false, true);
        for (k, v) in crate::keyval::pairs(opts) {
            let v = crate::keyval::strip_braces(v.trim()).trim().to_string();
            match k.trim() {
                "wd" => b.wd = Some(LengthExpr(v)),
                "ht" if !v.is_empty() => b.ht = Some(LengthExpr(v)),
                "dp" if !v.is_empty() => b.dp = Some(LengthExpr(v)),
                "sep" => b.sep = LengthExpr(v),
                "colsep" | "colsep*" => b.colsep = LengthExpr(v),
                "leftskip" => {
                    lfill = fills(&v);
                    b.skips.0 = nat(&v);
                }
                "rightskip" => {
                    rfill = fills(&v);
                    b.skips.1 = nat(&v);
                }
                "left" => {
                    lfill = false;
                    rfill = true;
                    b.skips = (
                        LengthExpr("0pt".into()),
                        nat(if v.is_empty() { "0pt" } else { &v }),
                    );
                }
                "center" => {
                    lfill = true;
                    rfill = true;
                    let n = nat(if v.is_empty() { "0pt" } else { &v });
                    b.skips = (n.clone(), n);
                }
                "right" => {
                    lfill = true;
                    rfill = false;
                    b.skips = (
                        nat(if v.is_empty() { "0pt" } else { &v }),
                        LengthExpr("0pt".into()),
                    );
                }
                "rounded" => b.round = [v.is_empty() || v == "true"; 2],
                "shadow" => b.shadow = v.is_empty() || v == "true",
                "ignorebg" => ignore_bg = true,
                "shade" => {
                    // folio's key (shipped themes): a horizontal shading to this colour
                    let (_, sb) = self.bcolor(&v);
                    b.shade = sb.or_else(|| self.settings.colors.eval(&v).ok());
                }
                _ => {}
            }
        }
        b.align = match (lfill, rfill) {
            (true, true) => 'c',
            (true, false) => 'r',
            _ => 'l',
        };
        if ignore_bg {
            b.bg = None;
        }
        b
    }

    fn colorbox_node(
        &mut self,
        body: Vec<Node>,
        fg: Option<Color>,
        bg: Option<Color>,
        rounded: bool,
    ) -> Node {
        let mut b = ColorBox::new(body);
        b.wd = Some(LengthExpr("0pt".into()));
        b.sep = LengthExpr("1pt".into());
        b.align = 'n';
        b.fg = fg;
        b.bg = bg;
        b.round = [rounded; 2];
        Node::Beamer(Box::new(BNode::ColorBox(Box::new(b))))
    }

    // ------------------------------------------------------------ sections

    fn beamer_section(&mut self, name: &str, c: &Command, out: &mut Vec<Node>) {
        let star = matches!(c.args.first().map(|x| &x.value), Some(ArgValue::Bool(true)));
        let short = if present(c.args.get(1)) {
            Some(self.conv_arg(c.args.get(1)))
        } else {
            None
        };
        let title = self.conv_arg(c.args.get(2));
        let short = short.unwrap_or_else(|| title.clone());
        let anchor = self.new_anchor();
        out.push(Node::Anchor(anchor.clone()));
        let plain = crate::tree::plain_text(&title);
        let level = match name {
            "section" => 1,
            "subsection" => 2,
            _ => 3,
        };
        if !star {
            self.counters.step(name);
            self.toc.push(crate::tree::TocEntry {
                list: crate::tree::ListOf::Contents,
                level,
                number: self.counters.the(name),
                title: short.clone(),
                plain: plain.clone(),
                anchor: anchor.clone(),
            });
        }
        let st = self.bm();
        match level {
            1 => {
                if !star {
                    st.section_no += 1;
                }
                st.subsection_no = 0;
                st.sections.push(NavSection {
                    head: short.clone(),
                    title: strip_breaks(short),
                    number: st.section_no,
                    in_toc: !star,
                    anchor,
                    frames: Vec::new(),
                    subsections: Vec::new(),
                });
                st.cur = (Some(st.sections.len() - 1), None);
            }
            2 => {
                if !star {
                    st.subsection_no += 1;
                }
                let n = st.subsection_no;
                if st.sections.is_empty() {
                    st.sections.push(NavSection::default());
                    st.cur.0 = Some(0);
                }
                if let Some(sec) = st.cur.0.and_then(|i| st.sections.get_mut(i)) {
                    sec.subsections.push(NavSub {
                        head: short.clone(),
                        title: strip_breaks(short),
                        number: n,
                        in_toc: !star,
                        anchor,
                        frames: Vec::new(),
                    });
                    st.cur.1 = Some(sec.subsections.len() - 1);
                }
            }
            _ => {}
        }
        let key = match level {
            1 => "section",
            2 => "subsection",
            _ => "subsubsection",
        };
        if let Some((star_body, body)) = self.bm().at_begin.get(key).cloned() {
            let ids = if star { star_body } else { Some(body) };
            if let Some(ids) = ids {
                self.list(&ids, out);
            }
        }
    }

    fn toc_request(&mut self, opts: &str) -> Toc {
        let mut t = Toc {
            current: self.bm().cur,
            ..Toc::default()
        };
        for (k, v) in crate::keyval::pairs(opts) {
            match k.trim() {
                "currentsection" => {
                    t.shade_other_sections = true;
                    t.hide_other_subsections = true;
                }
                "currentsubsection" => t.shade_other_subsections = true,
                "hideallsubsections" => t.hide_all_subsections = true,
                "hideothersubsections" => t.hide_other_subsections = true,
                "sectionstyle" | "subsectionstyle" => {
                    // show/shaded/hide per level: shaded others as currentsection does
                    if v.contains("shaded") {
                        if k.trim() == "sectionstyle" {
                            t.shade_other_sections = true;
                        } else {
                            t.shade_other_subsections = true;
                        }
                    }
                    if v.contains("hide") && k.trim() == "subsectionstyle" {
                        t.hide_other_subsections = true;
                    }
                }
                "sections" => {
                    let v = crate::keyval::strip_braces(v.trim());
                    let (a, b) = v.split_once('-').unwrap_or((v, v));
                    let a = a.trim().parse().unwrap_or(1);
                    let b = b.trim().parse().unwrap_or(usize::MAX);
                    t.sections = Some((a, b));
                }
                "firstsection" => t.first = v.trim().parse().ok(),
                "pausesections" => {
                    // a \pause before every section but the first (SPEC §5.10.3)
                    let n = self.toc_sections();
                    if let Some(cx) = self.bm().frame_cx.as_mut() {
                        let first = cx.ov.pauses;
                        let slide = i32::try_from(cx.ov.slide).unwrap_or(1);
                        let last = first + i32::try_from(n).unwrap_or(1) - 1;
                        if let Ok(m) = u32::try_from(last) {
                            cx.ov.max = cx.ov.max.max(m);
                        }
                        cx.ov.pauses = last.max(first);
                        t.reveal = usize::try_from(slide - first + 1).ok();
                    }
                }
                _ => {}
            }
        }
        t
    }

    /// The number of sections in the contents of the whole document (a scan of the
    /// source: `\tableofcontents[pausesections]` comes before most of them).
    fn toc_sections(&self) -> usize {
        let mut n = 0;
        for &id in self.ast.root_children() {
            self.ast.walk(id, |x| {
                if let folio_syntax::NodeKind::Command(c) = self.ast.kind(x) {
                    // `\section<mode>*`: the star follows the overlay specification
                    let star = c
                        .args
                        .iter()
                        .take(2)
                        .any(|a| matches!(a.value, ArgValue::Bool(true)));
                    if self.ast.str(c.name) == "section" && !star {
                        n += 1;
                    }
                }
            });
        }
        n.max(1)
    }

    // ------------------------------------------------------------ inserts

    /// `\insert...`: the current frame, section and title data (SPEC §5.10.4).
    fn insert(&mut self, name: &str, c: &Command, out: &mut Vec<Node>) -> bool {
        let st = self.bm();
        let (s, ss) = st.cur;
        let sec = s.and_then(|i| st.sections.get(i)).cloned();
        let sub = ss
            .and_then(|i| sec.as_ref().and_then(|x| x.subsections.get(i)))
            .cloned();
        let frame = st.frame;
        let (slide, ftitle, fsub) = st
            .frame_cx
            .as_ref()
            .map_or((1, Vec::new(), Vec::new()), |c| {
                (c.ov.slide, c.title.clone(), c.subtitle.clone())
            });
        let len = |b: &Self, i: usize| LengthExpr(b.arg_src(c.args.get(i)).unwrap_or_default());
        let fill = |b: &Self, i: usize| b.arg_src(c.args.get(i)).is_some_and(|t| t.contains("fil"));
        match name {
            "insertframenumber" | "insertpagenumber" => {
                out.push(Node::Text(frame.to_string()));
            }
            "insertslidenumber" => out.push(Node::Text(slide.to_string())),
            "inserttotalframenumber" => {
                out.push(Node::Beamer(Box::new(BNode::Nav(Nav::TotalFrames))));
            }
            "insertframetitle" => {
                out.extend(ftitle);
                out.push(Node::Beamer(Box::new(BNode::Nav(Nav::Continuation))));
            }
            "insertframesubtitle" => out.extend(fsub),
            "insertsection" | "insertsectionhead" => {
                out.extend(sec.map(|x| x.title).unwrap_or_default());
            }
            "insertsubsection" | "insertsubsectionhead" => {
                out.extend(sub.map(|x| x.title).unwrap_or_default());
            }
            "insertsectionnumber" | "insertsectionheadnumber" => {
                if let Some(x) = sec {
                    out.push(Node::Text(x.number.to_string()));
                }
            }
            "insertsubsectionnumber" | "insertsubsectionheadnumber" => {
                if let Some(x) = sub {
                    out.push(Node::Text(x.number.to_string()));
                }
            }
            "inserttitle" => out.extend(self.long("title")),
            "insertshorttitle" => out.extend(self.short("title")),
            "insertsubtitle" | "insertshortsubtitle" => out.extend(self.long("subtitle")),
            "insertauthor" => out.extend(self.long("author")),
            "insertshortauthor" => out.extend(self.short("author")),
            "insertinstitute" => out.extend(self.long("institute")),
            "insertshortinstitute" => out.extend(self.short("institute")),
            "insertdate" => {
                let d = self.title.date.clone().unwrap_or_else(|| {
                    vec![Node::Text(crate::build::today(
                        &self.language,
                        self.settings.today,
                    ))]
                });
                out.extend(d);
            }
            "insertshortdate" => {
                let d = self.short("date");
                if d.is_empty() {
                    out.push(Node::Text(crate::build::today(
                        &self.language,
                        self.settings.today,
                    )));
                } else {
                    out.extend(d);
                }
            }
            "insertlogo" => out.extend(self.long("logo")),
            "insertlecture" => out.extend(self.long("lecture")),
            "insertshortlecture" => out.extend(self.short("lecture")),
            "inserttitlegraphic" => out.extend(self.long("titlegraphic")),
            "insertsectionnavigationhorizontal" => {
                let n = Nav::SectionsHorizontal {
                    width: len(self, 0),
                    fill_left: fill(self, 1),
                    fill_right: fill(self, 2),
                };
                out.push(nav(n, s, ss));
            }
            "insertsubsectionnavigationhorizontal" => {
                let n = Nav::SubsectionsHorizontal {
                    width: len(self, 0),
                    fill_left: fill(self, 1),
                    fill_right: fill(self, 2),
                };
                out.push(nav(n, s, ss));
            }
            "insertsectionnavigation" => out.push(nav(Nav::Sections(len(self, 0)), s, ss)),
            "insertsubsectionnavigation" => {
                out.push(nav(Nav::Subsections(len(self, 0)), s, ss));
            }
            "insertnavigation" => out.push(nav(Nav::MiniFrames(len(self, 0)), s, ss)),
            "insertverticalnavigation" => out.push(nav(Nav::Vertical(len(self, 0)), s, ss)),
            "insertframestartpage"
            | "insertframeendpage"
            | "insertpresentationstartpage"
            | "insertpresentationendpage"
            | "insertappendixstartpage"
            | "insertappendixendpage"
            | "insertdocumentstartpage"
            | "insertdocumentendpage"
            | "insertvrule"
            | "inserthrule"
            | "insertslidenavigationsymbol"
            | "insertframenavigationsymbol"
            | "insertsubsectionnavigationsymbol"
            | "insertsectionnavigationsymbol"
            | "insertdocnavigationsymbol"
            | "insertbackfindforwardnavigationsymbol"
            | "insertpart"
            | "insertpartnumber"
            | "insertshortpart" => {}
            _ => return false,
        }
        true
    }

    /// The end of the document: the navigation and frame count go to the typesetter;
    /// material outside frames is dropped, as beamer drops it.
    pub(crate) fn beamer_finish(&mut self, body: &mut Vec<Node>) {
        let Some(st) = self.pkg.beamer.take() else {
            return;
        };
        if st.article {
            self.pkg.beamer = Some(st);
            return;
        }
        // the slides, also those of frames in groups (`{\setbeamertemplate..\begin{frame}..}`)
        fn slides(nodes: Vec<Node>, out: &mut Vec<Node>) {
            for n in nodes {
                match n {
                    Node::Beamer(b) if matches!(*b, BNode::Slide(_)) => out.push(Node::Beamer(b)),
                    Node::Group(g) | Node::Inline(g) => slides(g, out),
                    _ => {}
                }
            }
        }
        let mut kept = Vec::new();
        slides(std::mem::take(body), &mut kept);
        *body = kept;
        let mut doc = BeamerDoc {
            paper: st.paper,
            mode: st.mode,
            sections: st.sections.clone(),
            total_frames: st.frame,
            toc_style: st.inner.toc,
            compress: st.compress,
            ..BeamerDoc::default()
        };
        for n in themes::LAYOUT_COLORS {
            let (f, b) = st.styles.color(n, &self.settings.colors);
            doc.colors.push(((*n).to_string(), f, b));
        }
        for n in themes::LAYOUT_FONTS {
            doc.fonts.push(((*n).to_string(), st.styles.font(n)));
        }
        if !st.unknown_themes.is_empty() {
            doc.colors.push(("@unknown".into(), None, None));
        }
        self.settings.beamer = Some(Box::new(doc));
        self.pkg.beamer = Some(st);
    }
}

fn nav(n: Nav, _s: Option<usize>, _ss: Option<usize>) -> Node {
    Node::Beamer(Box::new(BNode::Nav(n)))
}

fn strut() -> Node {
    Node::Rule {
        raise: Some(Box::new(LengthExpr("-0.3\\baselineskip".into()))),
        width: LengthExpr("0pt".into()),
        height: LengthExpr("\\baselineskip".into()),
    }
}

fn is_sup(n: &Node) -> bool {
    matches!(
        n,
        Node::Box {
            kind: BoxKind::Sup,
            ..
        }
    )
}

/// The nodes without line breaks (short forms in the head and foot lines).
fn strip_breaks(v: Vec<Node>) -> Vec<Node> {
    v.into_iter()
        .map(|n| match n {
            Node::LineBreak { .. } => Node::Space,
            Node::Group(g) => Node::Group(strip_breaks(g)),
            other => other,
        })
        .collect()
}
