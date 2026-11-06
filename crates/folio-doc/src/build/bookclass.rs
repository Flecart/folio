//! Builder cases for the book-class families (SPEC §5.7, `bookclasses.rs`): memoir's
//! and KOMA-Script's document commands and environments. Their layout and style
//! commands (`\chapterstyle`, `\setkomafont`, `\KOMAoptions`, `\makeevenhead`, ...) are
//! accepted without effect; the ones that typeset are lowered to the standard nodes.

use super::Builder;
use crate::tree::{ClassFamily, EnvKind, FontDecl, ListOf, Node, Series, TocEntry};
use folio_syntax::ast::{ArgValue, Command, Environment};

/// memoir and KOMA-Script commands that only set up layout or style (no output).
fn is_style_command(family: &ClassFamily, name: &str) -> bool {
    match family {
        ClassFamily::Memoir => matches!(
            name,
            "chapterstyle"
                | "headstyles"
                | "makepagestyle"
                | "aliaspagestyle"
                | "copypagestyle"
                | "makeevenhead"
                | "makeoddhead"
                | "makeevenfoot"
                | "makeoddfoot"
                | "makeheadrule"
                | "makefootrule"
                | "makeheadfootruleprefix"
                | "makepsmarks"
                | "makeheadposition"
                | "makefootposition"
                | "nouppercaseheads"
                | "uppercaseheads"
                | "createmark"
                | "setsecheadstyle"
                | "setsubsecheadstyle"
                | "setsubsubsecheadstyle"
                | "setparaheadstyle"
                | "setsubparaheadstyle"
                | "setbeforesecskip"
                | "setaftersecskip"
                | "setbeforesubsecskip"
                | "setaftersubsecskip"
                | "setbeforesubsubsecskip"
                | "setaftersubsubsecskip"
                | "setbeforeparaskip"
                | "setafterparaskip"
                | "setsecindent"
                | "setsubsecindent"
                | "setsubsubsecindent"
                | "setparaindent"
                | "setsecnumformat"
                | "hangsecnum"
                | "defaultsecnum"
                | "midsloppy"
                | "sloppybottom"
                | "abnormalparskip"
                | "nonzeroparskip"
                | "traditionalparskip"
                | "checkandfixthelayout"
                | "checkthelayout"
                | "settypeblocksize"
                | "setlrmargins"
                | "setlrmarginsandblock"
                | "setulmargins"
                | "setulmarginsandblock"
                | "setheaderspaces"
                | "setmarginnotes"
                | "settrimmedsize"
                | "setheadfoot"
                | "setstocksize"
                | "settrims"
                | "stockaiv"
                | "stockav"
                | "stockletter"
                | "stocklegal"
                | "stockexecutive"
                | "pageaiv"
                | "pageav"
                | "pageletter"
                | "pagelegal"
                | "pageexecutive"
                | "semiisopage"
                | "isopage"
                | "medievalpage"
                | "openany"
                | "openright"
                | "openleft"
                | "openoutside"
                | "openinside"
                | "addappheadtotoc"
                | "newsubfloat"
                | "cftsetindents"
                | "setpnumwidth"
                | "setrmarg"
                | "settocpreprocessor"
                | "cftinserthook"
                | "newfixedcaption"
                | "renewfixedcaption"
                | "abstractintoc"
                | "abstractnum"
                | "abstractrunin"
                | "thanksmarkseries"
                | "symbolthanksmark"
                | "epigraphposition"
                | "epigraphtextposition"
                | "epigraphsourceposition"
                | "epigraphfontsize"
                | "footmarkstyle"
                | "footmarkwidth"
                | "feetabovefloat"
                | "feetbelowfloat"
                | "tightlists"
                | "firmlists"
                | "defaultlists"
                | "OnehalfSpacing"
                | "DoubleSpacing"
                | "SingleSpacing"
                | "makepagenote"
                | "printpagenotes"
                | "cftaddtitleline"
                | "cftaddnumtitleline"
                | "setsidebars"
                | "needspace"
                | "Needspace"
                | "nobibintoc"
                | "bibintoc"
                | "noindexintoc"
                | "indexintoc"
                | "showindexmarks"
                | "hideindexmarks"
                | "maxsecnumdepth"
                | "maxtocdepth"
                | "newinputstream"
                | "openinputfile"
                | "closeinputstream"
                | "readstream"
        ),
        ClassFamily::Koma(_) => matches!(
            name,
            "KOMAoptions"
                | "KOMAoption"
                | "setkomafont"
                | "addtokomafont"
                | "setkomavar"
                | "setpartpreamble"
                | "setchapterpreamble"
                | "deffootnote"
                | "deffootnotemark"
                | "RedeclareSectionCommand"
                | "DeclareSectionCommand"
                | "ProvideSectionCommand"
                | "RedeclareSectionCommands"
                | "DeclareSectionCommands"
                | "DeclareNewSectionCommand"
                | "automark"
                | "manualmark"
                | "clearpairofpagestyles"
                | "clearmainofpairofpagestyles"
                | "clearplainofpairofpagestyles"
                | "recalctypearea"
                | "typearea"
                | "areaset"
                | "setcapindent"
                | "setcapwidth"
                | "setcapmargin"
                | "AfterTOCHead"
                | "BeforeStartingTOC"
                | "AfterStartingTOC"
                | "DeclareTOCStyleEntry"
                | "DeclareTOCStyleEntries"
                | "DeclareNewTOC"
                | "setuptoc"
                | "unsettoc"
                | "raggedsection"
                | "subtitle"
                | "publishers"
                | "dedication"
                | "extratitle"
                | "titlehead"
                | "uppertitleback"
                | "lowertitleback"
                | "subject"
                | "frontispiece"
        ),
        ClassFamily::Standard | ClassFamily::Ams => false,
    }
}

impl Builder<'_> {
    /// A memoir or KOMA-Script document command. Returns `true` if it was handled.
    pub(super) fn bookclass_command(
        &mut self,
        name: &str,
        c: &Command,
        out: &mut Vec<Node>,
    ) -> bool {
        let family = self.class.family;
        if family == ClassFamily::Standard {
            return false;
        }
        if family == ClassFamily::Memoir && crate::bookclasses::is_memoir_layout(name) {
            // the layout is the preamble's (a manual that shows the commands in its
            // text does not relayout)
            if self.boxes.in_body {
                return true;
            }
            let args = c
                .args
                .iter()
                .map(|a| self.arg_src(Some(a)).unwrap_or_default())
                .collect();
            self.settings.memoir_layout.push((name.to_string(), args));
            return true;
        }
        if is_style_command(&family, name) {
            return true;
        }
        let star = matches!(c.args.first().map(|x| &x.value), Some(ArgValue::Bool(true)));
        match (family, name) {
            // memoir's lists put themselves in the contents (the starred forms don't)
            (ClassFamily::Memoir, "tableofcontents" | "listoffigures" | "listoftables") => {
                let (list, title) = match name {
                    "tableofcontents" => (ListOf::Contents, ("contentsname", "Contents")),
                    "listoffigures" => (ListOf::Figures, ("listfigurename", "List of Figures")),
                    _ => (ListOf::Tables, ("listtablename", "List of Tables")),
                };
                if !star && !self.toc_off {
                    let t = self
                        .settings
                        .names
                        .get(title.0)
                        .cloned()
                        .unwrap_or_else(|| title.1.to_string());
                    self.toc.push(TocEntry {
                        list: ListOf::Contents,
                        level: 0,
                        number: String::new(),
                        title: vec![Node::Text(t.clone())],
                        plain: t,
                        anchor: format!("@listof{list:?}"),
                    });
                }
                out.push(Node::ListOf(list));
                true
            }
            // KOMA-Script: unnumbered headings with a contents entry (`\addchap*`: none)
            (ClassFamily::Koma(_), "addchap" | "addsec" | "addpart") => {
                let level = match name {
                    "addchap" if self.class.has_chapters() => "chapter",
                    "addpart" => "part",
                    _ => "section",
                };
                let short = match c.args.get(1).map(|x| &x.value) {
                    Some(ArgValue::Nodes(_)) => Some(self.conv_arg(c.args.get(1))),
                    _ => None,
                };
                let title = self.conv_arg(c.args.get(2));
                self.heading_of(level, true, !star, short, title, out);
                true
            }
            // KOMA-Script `\minisec{t}`: a sans bold line, no number, kept with the text
            (ClassFamily::Koma(_), "minisec") => {
                let mut g = vec![
                    Node::Font(FontDecl::Family(crate::tree::Family::Sans)),
                    Node::Font(FontDecl::Series(Series::Bold)),
                ];
                g.extend(self.conv_arg(c.args.first()));
                out.push(Node::ParBreak);
                out.push(Node::NoIndent);
                out.push(Node::Group(g));
                out.push(Node::ParBreak);
                true
            }
            // KOMA-Script `\dictum[author]{text}`: a small flush-right quotation
            (ClassFamily::Koma(_), "dictum") | (ClassFamily::Memoir, "epigraph") => {
                let (text, who) = if name == "dictum" {
                    (self.conv_arg(c.args.get(1)), self.conv_arg(c.args.first()))
                } else {
                    (self.conv_arg(c.args.first()), self.conv_arg(c.args.get(1)))
                };
                let mut body = vec![Node::Font(FontDecl::Size(crate::tree::Size::Small))];
                body.extend(text);
                if !who.is_empty() {
                    body.push(Node::ParBreak);
                    body.extend(who);
                }
                out.push(Node::Env {
                    kind: EnvKind::FlushRight,
                    body: vec![Node::Group(body)],
                });
                true
            }
            // memoir's documentation commands: `\cmd{\x}`/`\cmdprint{\x}` and `\cs{x}` print
            // the command name in typewriter type, `\meta{x}` is ⟨x⟩ in italics,
            // `\marg`/`\oarg`/`\parg` put it in `{}`/`[]`/`()`
            (ClassFamily::Memoir, "cmd" | "cmdprint" | "cs") => {
                let raw = self.arg_src(c.args.first()).unwrap_or_default();
                let text = if name == "cs" {
                    format!("\\{raw}")
                } else {
                    raw
                };
                out.push(Node::Group(vec![
                    Node::Font(FontDecl::Family(crate::tree::Family::Mono)),
                    Node::Text(text),
                ]));
                true
            }
            (ClassFamily::Memoir, "meta" | "marg" | "oarg" | "parg") => {
                let mut inner = vec![
                    Node::Text("\u{27e8}".into()),
                    Node::Font(FontDecl::Shape(crate::tree::Shape::Italic)),
                ];
                inner.extend(self.conv_arg(c.args.first()));
                inner.push(Node::ItalicCorr);
                let meta = Node::Group(vec![Node::Group(inner), Node::Text("\u{27e9}".into())]);
                let (l, r) = match name {
                    "marg" => ("{", "}"),
                    "oarg" => ("[", "]"),
                    "parg" => ("(", ")"),
                    _ => ("", ""),
                };
                let tt = |t: &str| {
                    Node::Group(vec![
                        Node::Font(FontDecl::Family(crate::tree::Family::Mono)),
                        Node::Text(t.into()),
                    ])
                };
                if !l.is_empty() {
                    out.push(tt(l));
                }
                out.push(meta);
                if !r.is_empty() {
                    out.push(tt(r));
                }
                true
            }
            // memoir `\book`: a part
            (ClassFamily::Memoir, "book") => {
                let title = self.conv_arg(c.args.get(2));
                self.heading_of("part", star, !star, None, title, out);
                true
            }
            // memoir `\appendixpage`: a part-like page "Appendices"
            (ClassFamily::Memoir, "appendixpage") => {
                let title = vec![Node::Text("Appendices".into())];
                self.heading_of("part", true, !star, None, title, out);
                true
            }
            // memoir `\clearforchapter`, `\cleartorecto`; `\cleartoverso` as `\clearpage`
            (ClassFamily::Memoir, "clearforchapter" | "cleartorecto") => {
                out.push(Node::ClearPage {
                    double: self.class.openright || name == "cleartorecto",
                });
                true
            }
            (ClassFamily::Memoir, "cleartoverso") => {
                out.push(Node::ClearPage { double: false });
                true
            }
            // memoir `\plainbreak{n}`, `\fancybreak{text}`, `\pfbreak`: a blank line
            // space between paragraphs (the fancy text centred)
            (ClassFamily::Memoir, "plainbreak" | "pfbreak") => {
                out.push(Node::ParBreak);
                out.push(Node::VSkip {
                    len: crate::tree::LengthExpr("\\baselineskip".into()),
                    add: false,
                });
                out.push(Node::NoIndent);
                true
            }
            (ClassFamily::Memoir, "fancybreak" | "plainfancybreak") => {
                let body = self.conv_arg(c.args.last());
                out.push(Node::Env {
                    kind: EnvKind::Center,
                    body,
                });
                out.push(Node::NoIndent);
                true
            }
            // memoir `\legend{text}`: an unnumbered caption line
            (ClassFamily::Memoir, "legend") => {
                let body = self.conv_arg(c.args.first());
                out.push(Node::Env {
                    kind: EnvKind::Center,
                    body,
                });
                true
            }
            _ => false,
        }
    }

    /// A memoir or KOMA-Script environment. Returns `true` if it was handled.
    pub(super) fn bookclass_environment(
        &mut self,
        name: &str,
        e: &Environment,
        out: &mut Vec<Node>,
    ) -> bool {
        let family = self.class.family;
        match (family, name) {
            // memoir `titlingpage`: a title page in the `titlingpage` (empty) style
            (ClassFamily::Memoir, "titlingpage") => {
                let mut body = Vec::new();
                self.list(&e.body, &mut body);
                out.push(Node::ClearPage { double: false });
                out.push(Node::PageStyle {
                    style: "empty".into(),
                    this_page: true,
                });
                out.extend(body);
                out.push(Node::ClearPage {
                    double: self.class.openright,
                });
                true
            }
            // memoir's margin environments and KOMA-Script's `addmargin`: the body
            (ClassFamily::Memoir, "adjustwidth" | "adjustwidth*" | "vplace" | "KeepFromToc")
            | (ClassFamily::Koma(_), "addmargin" | "addmargin*") => {
                self.list(&e.body, out);
                true
            }
            (ClassFamily::Memoir, "epigraphs") => {
                let mut body = Vec::new();
                self.list(&e.body, &mut body);
                out.push(Node::Env {
                    kind: EnvKind::FlushRight,
                    body,
                });
                true
            }
            _ => false,
        }
    }
}
