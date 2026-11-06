//! Expanded AST → document tree (SPEC §5).
//!
//! The builder walks the expanded AST once, in source order. It interprets the
//! preamble (class, packages, title data, theorem and list declarations), numbers
//! everything that is numbered (§5.4), binds labels (§5.5, D-004), collects the TOC,
//! LOF and LOT, and produces [`Node`]s. Counter values never depend on layout, so they
//! are final here; only page numbers are left to the §7 fixpoint.

use crate::counters::{Counters, FmtPart, NumStyle};
use crate::keyval;
use crate::language::Language;
use crate::packages::{self, PackageRegistry};
use crate::tree::{
    BoxKind, Caption, Cell, ClassInfo, ColAlign, Column, Document, EnvKind, FloatKind, FontDecl,
    HRule, Item, LabelInfo, LengthExpr, ListKind, ListOf, ListOpts, MathEnv, Node, ParDecl,
    RefKind, Settings, Size, TabRow, Tabular, TabularKind, Theorem, TitleData, TocEntry,
};
use crate::tree::{ClassFamily, Family, Logo, PageVar, Series, Shape};
use folio_diag::{codes, DiagSink, Diagnostic, Span};
use folio_syntax::ast::{Arg, ArgShape, ArgValue, AssignOp, Command, Environment, MathDelim};
use folio_syntax::{Ast, NodeId, NodeKind};
use std::collections::BTreeMap;

mod beamer;
mod bib;
mod bookclass;
mod boxes;
mod color;
mod listings;

/// Options of the builder.
#[derive(Clone, Debug)]
pub struct BuildOptions {
    /// The date `\today` prints, as (year, month, day).
    pub today: (i32, u32, u32),
}

impl Default for BuildOptions {
    fn default() -> Self {
        BuildOptions {
            today: (1970, 1, 1),
        }
    }
}

#[derive(Clone, Debug)]
struct TheoremDef {
    counter: Option<String>,
    title: String,
    style: String,
}

#[derive(Clone, Debug, Default)]
struct ListDefaults {
    /// enumitem `\setlist[name]{keys}` per list name ("" = all lists), with level.
    keys: Vec<(String, Option<u8>, String)>,
}

#[derive(Clone, Debug)]
struct CurLabel {
    value: String,
    counter: String,
    name: String,
    #[allow(dead_code)] // kept for the hyperref anchor of the label target
    anchor: String,
}

/// The builder state.
struct Builder<'a> {
    ast: &'a Ast,
    sink: &'a mut DiagSink,
    opts: BuildOptions,
    counters: Counters,
    class: ClassInfo,
    settings: Settings,
    registry: PackageRegistry,
    labels: BTreeMap<String, LabelInfo>,
    toc: Vec<TocEntry>,
    cur: Option<CurLabel>,
    anchors: u32,
    title: TitleData,
    /// ICML's author list state (SPEC §5.7).
    icml: crate::classes::IcmlState,
    theorems: BTreeMap<String, TheoremDef>,
    theorem_style: String,
    /// Undo log of `\thex` redefinitions per open group (they are local, SPEC §5.4).
    format_undo: Vec<Vec<(String, Vec<FmtPart>)>>,
    /// `\addcontentsline` is redefined to do nothing (`\renewcommand{\addcontentsline}[3]{}`):
    /// headings and captions write no contents entries (SPEC §5.4).
    toc_off: bool,
    /// listings: `\lstset` keys, styles and languages.
    lst: listings::LstState,
    list_defaults: ListDefaults,
    new_lists: BTreeMap<String, (ListKind, u8)>,
    list_depth: [u8; 4],
    column_types: BTreeMap<char, (usize, Vec<NodeId>)>,
    in_float: Option<FloatKind>,
    float_pending_labels: Vec<(String, Span)>,
    float_has_caption: bool,
    sub_counter: u32,
    in_minipage: u32,
    appendix: bool,
    mainmatter: bool,
    language: String,
    subequation: Option<(String, u32)>,
    warned: std::collections::BTreeSet<String>,
    index: Vec<crate::tree::IndexEntry>,
    /// tcolorbox/adjustbox/wrapfig/... state (SPEC §5.8, `build/boxes.rs`).
    boxes: boxes::BoxState,
    /// beamer's state (SPEC §5.10, `build/beamer.rs`).
    beamer: Option<Box<beamer::BeamerState>>,
}

/// Builds the document tree from an expanded AST.
pub fn build(ast: &Ast, opts: BuildOptions, sink: &mut DiagSink) -> Document {
    let today = opts.today;
    let mut b = Builder {
        ast,
        sink,
        opts,
        counters: Counters::article(),
        class: ClassInfo {
            name: "article".into(),
            size: 10,
            options: Vec::new(),
            twoside: false,
            twocolumn: false,
            paper: "letterpaper".into(),
            titlepage: false,
            openright: false,
            family: ClassFamily::Standard,
        },
        settings: Settings {
            encoding: "OT1".into(),
            language: "english".into(),
            page_style: "plain".into(),
            today,
            ..Settings::default()
        },
        registry: PackageRegistry::new(),
        labels: BTreeMap::new(),
        toc: Vec::new(),
        cur: None,
        anchors: 0,
        title: TitleData::default(),
        icml: crate::classes::IcmlState::default(),
        theorems: BTreeMap::new(),
        boxes: boxes::BoxState::default(),
        beamer: None,
        theorem_style: "plain".into(),
        format_undo: Vec::new(),
        toc_off: false,
        lst: listings::LstState::default(),
        list_defaults: ListDefaults::default(),
        new_lists: BTreeMap::new(),
        list_depth: [0; 4],
        column_types: BTreeMap::new(),
        in_float: None,
        float_pending_labels: Vec::new(),
        float_has_caption: false,
        sub_counter: 0,
        in_minipage: 0,
        appendix: false,
        mainmatter: true,
        language: "english".into(),
        subequation: None,
        warned: std::collections::BTreeSet::new(),
        index: Vec::new(),
    };
    let mut body = Vec::new();
    let children = ast.root_children().to_vec();
    let mut seen_doc = false;
    // the preamble is walked as a list, so TeX's register syntax (`\clubpenalty=10000`)
    // is read there too; its material is not typeset (LaTeX would complain)
    let doc_at = children.iter().position(
        |&id| matches!(ast.kind(id), NodeKind::Environment(e) if ast.str(e.name) == "document"),
    );
    let pre_end = doc_at.unwrap_or(children.len());
    let mut scratch = Vec::new();
    b.list(&children[..pre_end], &mut scratch);
    for &id in &children[pre_end..] {
        if let NodeKind::Environment(e) = ast.kind(id) {
            if !seen_doc && ast.str(e.name) == "document" {
                seen_doc = true;
                b.begin_document();
                let mut out = Vec::new();
                b.list(&e.body, &mut out);
                body = out;
            }
        }
    }
    b.beamer_finish(&mut body);
    // the submission line-number rulers of conference styles (SPEC §6.3 item 6): drawn
    // when the style's own switch says the copy is not final
    for (name, v) in &ast.stats.booleans {
        let r = match (name.as_str(), v) {
            ("iclrfinal", false) => Some(crate::classes::Ruler::Iclr),
            ("icmlshowauthors", false) => Some(crate::classes::Ruler::Icml),
            _ => None,
        };
        if r.is_some() && b.settings.ruler.is_none() {
            b.settings.ruler = r;
        }
    }
    Document {
        class: b.class,
        settings: b.settings,
        body,
        labels: b.labels,
        toc: b.toc,
        citations: BTreeMap::new(),
        index: b.index,
    }
}

/// Text with interword spaces as nodes.
fn words_nodes(s: &str) -> Vec<Node> {
    let mut v = Vec::new();
    for (i, w) in s.split(' ').filter(|w| !w.is_empty()).enumerate() {
        if i > 0 {
            v.push(Node::Space);
        }
        v.push(Node::Text(w.to_string()));
    }
    v
}

/// Converts a fragment of the AST (e.g. the argument of `\text` in math) into tree
/// nodes, with default builder state.
pub fn fragment(ast: &Ast, ids: &[NodeId]) -> Vec<Node> {
    let mut sink = DiagSink::new();
    let mut b = Builder {
        ast,
        sink: &mut sink,
        opts: BuildOptions::default(),
        counters: Counters::article(),
        class: ClassInfo {
            name: "article".into(),
            size: 10,
            options: Vec::new(),
            twoside: false,
            twocolumn: false,
            paper: "letterpaper".into(),
            titlepage: false,
            openright: false,
            family: ClassFamily::Standard,
        },
        settings: Settings::default(),
        registry: PackageRegistry::new(),
        labels: BTreeMap::new(),
        toc: Vec::new(),
        cur: None,
        anchors: 0,
        title: TitleData::default(),
        icml: crate::classes::IcmlState::default(),
        theorems: BTreeMap::new(),
        boxes: boxes::BoxState::default(),
        beamer: None,
        theorem_style: String::new(),
        format_undo: Vec::new(),
        toc_off: false,
        lst: listings::LstState::default(),
        list_defaults: ListDefaults::default(),
        new_lists: BTreeMap::new(),
        list_depth: [0; 4],
        column_types: BTreeMap::new(),
        in_float: None,
        float_pending_labels: Vec::new(),
        float_has_caption: false,
        sub_counter: 0,
        in_minipage: 0,
        appendix: false,
        mainmatter: true,
        language: "english".into(),
        subequation: None,
        warned: std::collections::BTreeSet::new(),
        index: Vec::new(),
    };
    let mut out = Vec::new();
    b.list(ids, &mut out);
    out
}

// ---------------------------------------------------------------- helpers

fn month_name(lang: &str, m: u32) -> &'static str {
    const EN: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    const DE: [&str; 12] = [
        "Januar",
        "Februar",
        "M\u{e4}rz",
        "April",
        "Mai",
        "Juni",
        "Juli",
        "August",
        "September",
        "Oktober",
        "November",
        "Dezember",
    ];
    const FR: [&str; 12] = [
        "janvier",
        "f\u{e9}vrier",
        "mars",
        "avril",
        "mai",
        "juin",
        "juillet",
        "ao\u{fb}t",
        "septembre",
        "octobre",
        "novembre",
        "d\u{e9}cembre",
    ];
    let i = (m.clamp(1, 12) - 1) as usize;
    match Language::from_babel(lang) {
        Language::German => DE[i],
        Language::French => FR[i],
        _ => EN[i],
    }
}

/// `\today` in a babel language.
pub fn today(lang: &str, (y, m, d): (i32, u32, u32)) -> String {
    match Language::from_babel(lang) {
        Language::German => format!("{d}. {} {y}", month_name(lang, m)),
        Language::French => {
            let day = if d == 1 {
                "1er".to_string()
            } else {
                d.to_string()
            };
            format!("{day} {} {y}", month_name(lang, m))
        }
        _ => format!("{} {d}, {y}", month_name(lang, m)),
    }
}

/// Default name strings of the classes (`\contentsname`, `\figurename`, ...).
pub fn default_name(name: &str, class: &str) -> &'static str {
    match name {
        "contentsname" => "Contents",
        "listfigurename" => "List of Figures",
        "listtablename" => "List of Tables",
        "figurename" => "Figure",
        "tablename" => "Table",
        "abstractname" => "Abstract",
        "refname" => "References",
        "bibname" => "Bibliography",
        "indexname" => "Index",
        "chaptername" => "Chapter",
        "appendixname" => "Appendix",
        "partname" => "Part",
        "proofname" => "Proof",
        "lstlistingname" => "Listing",
        _ => {
            let _ = class;
            ""
        }
    }
}

fn unicode_accent(cmd: &str) -> Option<char> {
    Some(match cmd {
        "`" => '\u{300}',
        "'" => '\u{301}',
        "^" => '\u{302}',
        "~" => '\u{303}',
        "=" => '\u{304}',
        "u" => '\u{306}',
        "." => '\u{307}',
        "\"" => '\u{308}',
        "r" => '\u{30a}',
        "H" => '\u{30b}',
        "v" => '\u{30c}',
        "d" => '\u{323}',
        "c" => '\u{327}',
        "k" => '\u{328}',
        "b" => '\u{331}',
        "t" => '\u{361}',
        _ => return None,
    })
}

/// Composes base + combining accent into a precomposed character, when one exists.
pub fn compose(base: char, accent: char) -> Option<char> {
    let table: &[(char, char, char)] = &[
        ('a', '\u{300}', 'à'),
        ('e', '\u{300}', 'è'),
        ('i', '\u{300}', 'ì'),
        ('o', '\u{300}', 'ò'),
        ('u', '\u{300}', 'ù'),
        ('A', '\u{300}', 'À'),
        ('E', '\u{300}', 'È'),
        ('I', '\u{300}', 'Ì'),
        ('O', '\u{300}', 'Ò'),
        ('U', '\u{300}', 'Ù'),
        ('a', '\u{301}', 'á'),
        ('e', '\u{301}', 'é'),
        ('i', '\u{301}', 'í'),
        ('o', '\u{301}', 'ó'),
        ('u', '\u{301}', 'ú'),
        ('y', '\u{301}', 'ý'),
        ('c', '\u{301}', 'ć'),
        ('n', '\u{301}', 'ń'),
        ('s', '\u{301}', 'ś'),
        ('z', '\u{301}', 'ź'),
        ('A', '\u{301}', 'Á'),
        ('E', '\u{301}', 'É'),
        ('I', '\u{301}', 'Í'),
        ('O', '\u{301}', 'Ó'),
        ('U', '\u{301}', 'Ú'),
        ('Y', '\u{301}', 'Ý'),
        ('a', '\u{302}', 'â'),
        ('e', '\u{302}', 'ê'),
        ('i', '\u{302}', 'î'),
        ('o', '\u{302}', 'ô'),
        ('u', '\u{302}', 'û'),
        ('A', '\u{302}', 'Â'),
        ('E', '\u{302}', 'Ê'),
        ('I', '\u{302}', 'Î'),
        ('O', '\u{302}', 'Ô'),
        ('U', '\u{302}', 'Û'),
        ('a', '\u{303}', 'ã'),
        ('o', '\u{303}', 'õ'),
        ('n', '\u{303}', 'ñ'),
        ('A', '\u{303}', 'Ã'),
        ('O', '\u{303}', 'Õ'),
        ('N', '\u{303}', 'Ñ'),
        ('a', '\u{308}', 'ä'),
        ('e', '\u{308}', 'ë'),
        ('i', '\u{308}', 'ï'),
        ('o', '\u{308}', 'ö'),
        ('u', '\u{308}', 'ü'),
        ('y', '\u{308}', 'ÿ'),
        ('A', '\u{308}', 'Ä'),
        ('E', '\u{308}', 'Ë'),
        ('I', '\u{308}', 'Ï'),
        ('O', '\u{308}', 'Ö'),
        ('U', '\u{308}', 'Ü'),
        ('Y', '\u{308}', 'Ÿ'),
        ('c', '\u{327}', 'ç'),
        ('C', '\u{327}', 'Ç'),
        ('s', '\u{327}', 'ş'),
        ('a', '\u{30a}', 'å'),
        ('A', '\u{30a}', 'Å'),
        ('u', '\u{30a}', 'ů'),
        ('c', '\u{30c}', 'č'),
        ('s', '\u{30c}', 'š'),
        ('z', '\u{30c}', 'ž'),
        ('r', '\u{30c}', 'ř'),
        ('e', '\u{30c}', 'ě'),
        ('n', '\u{30c}', 'ň'),
        ('C', '\u{30c}', 'Č'),
        ('S', '\u{30c}', 'Š'),
        ('Z', '\u{30c}', 'Ž'),
        ('R', '\u{30c}', 'Ř'),
        ('E', '\u{30c}', 'Ě'),
        ('o', '\u{30b}', 'ő'),
        ('u', '\u{30b}', 'ű'),
        ('a', '\u{328}', 'ą'),
        ('e', '\u{328}', 'ę'),
        ('a', '\u{306}', 'ă'),
        ('g', '\u{306}', 'ğ'),
        ('z', '\u{307}', 'ż'),
        ('I', '\u{307}', 'İ'),
        ('a', '\u{304}', 'ā'),
        ('e', '\u{304}', 'ē'),
        ('o', '\u{304}', 'ō'),
    ];
    table
        .iter()
        .find(|(b, a, _)| *b == base && *a == accent)
        .map(|t| t.2)
}

/// Text symbols: command name → Unicode text.
fn text_symbol(name: &str) -> Option<&'static str> {
    Some(match name {
        "%" => "%",
        "&" => "&",
        "#" => "#",
        "$" => "$",
        "_" => "\u{F05F}",
        "ss" => "ß",
        "ae" => "æ",
        "AE" => "Æ",
        "oe" => "œ",
        "OE" => "Œ",
        "o" => "ø",
        "O" => "Ø",
        "aa" => "å",
        "AA" => "Å",
        "l" => "ł",
        "L" => "Ł",
        "i" => "ı",
        "j" => "ȷ",
        "textquoteleft" => "\u{2018}",
        "textquoteright" => "\u{2019}",
        "textquotedblleft" => "\u{201c}",
        "textquotedblright" => "\u{201d}",
        "textendash" => "\u{2013}",
        "textemdash" => "\u{2014}",
        "quotedblbase" | "glqq" => "\u{201e}",
        "grqq" => "\u{201c}",
        "glq" | "quotesinglbase" => "\u{201a}",
        "grq" => "\u{2018}",
        "guillemotleft" | "guillemetleft" | "flqq" => "«",
        "guillemotright" | "guillemetright" | "frqq" => "»",
        "guilsinglleft" | "flq" => "‹",
        "guilsinglright" | "frq" => "›",
        "textexclamdown" => "¡",
        "textquestiondown" => "¿",
        "pounds" | "textsterling" => "£",
        "texteuro" | "euro" => "€",
        "textdegree" => "°",
        "textcelsius" => "℃",
        "textmu" => "µ",
        "texttrademark" => "™",
        "textregistered" => "®",
        "copyright" | "textcopyright" => "©",
        "textonehalf" => "½",
        "textonequarter" => "¼",
        "textthreequarters" => "¾",
        "textpm" => "±",
        "texttimes" => "×",
        "textdiv" => "÷",
        "textcent" => "¢",
        "textyen" => "¥",
        "textordfeminine" => "ª",
        "textordmasculine" => "º",
        "textperiodcentered" => "·",
        "textasciitilde" => "\u{F07E}",
        "textasciicircum" => "\u{F05E}",
        "textunderscore" => "\u{F05F}",
        "textvisiblespace" => "␣",
        "textperthousand" => "‰",
        "textbigcircle" => "◯",
        "textthreesuperior" => "³",
        "texttwosuperior" => "²",
        "textonesuperior" => "¹",
        "textsection" => "§",
        "textparagraph" => "¶",
        "textdagger" => "†",
        "textdaggerdbl" => "‡",
        "textbullet" => "•",
        "textless" => "\u{F03C}",
        "textgreater" => "\u{F03E}",
        "textbar" => "\u{F07C}",
        "textbackslash" => "\u{F05C}",
        "textbraceleft" => "\u{F07B}",
        "textbraceright" => "\u{F07D}",
        "S" => "§",
        "P" => "¶",
        "dag" => "†",
        "ddag" => "‡",
        "{" => "\u{F07B}",
        "}" => "\u{F07D}",
        "textellipsis" | "dots" | "ldots" => "…",
        "slash" => "/",
        "textasteriskcentered" => "∗",
        _ => return None,
    })
}

fn hspace_of(name: &str) -> Option<&'static str> {
    Some(match name {
        "," | "thinspace" => "0.16667em",
        ":" | ">" | "medspace" => "0.22222em",
        ";" | "thickspace" => "0.27777em",
        "!" | "negthinspace" => "-0.16667em",
        "quad" => "1em",
        "qquad" => "2em",
        "enspace" => "0.5em",
        "enskip" => "0.5em",
        _ => return None,
    })
}

impl Builder<'_> {
    fn s(&self, sym: folio_syntax::Sym) -> &str {
        self.ast.str(sym)
    }

    fn src(&self, ids: &[NodeId]) -> String {
        folio_syntax::print_nodes(self.ast, ids)
    }

    fn arg_src(&self, a: Option<&Arg>) -> Option<String> {
        match &a?.value {
            ArgValue::Nodes(n) => Some(self.src(n).trim().to_string()),
            ArgValue::Verbatim(s) => Some(self.s(*s).to_string()),
            _ => None,
        }
    }

    fn arg_text(&self, a: Option<&Arg>) -> Option<String> {
        match &a?.value {
            ArgValue::Nodes(n) => Some(
                self.ast
                    .plain_text(n)
                    .unwrap_or_else(|| self.src(n))
                    .trim()
                    .to_string(),
            ),
            ArgValue::Verbatim(s) => Some(self.s(*s).to_string()),
            _ => None,
        }
    }

    fn conv_arg(&mut self, a: Option<&Arg>) -> Vec<Node> {
        let mut out = Vec::new();
        if let Some(ArgValue::Nodes(n)) = a.map(|a| &a.value) {
            let n = n.clone();
            self.list(&n, &mut out);
        }
        out
    }

    fn warn_once(&mut self, key: &str, span: Span, msg: String) {
        if self.warned.insert(key.to_string()) {
            self.sink
                .emit(Diagnostic::new(codes::DOC_UNSUPPORTED, msg).with_primary(span, "here"));
        }
    }

    fn new_anchor(&mut self) -> String {
        self.anchors += 1;
        format!("@a{}", self.anchors)
    }

    /// `\refstepcounter`: steps and makes the counter the label target.
    fn refstep(&mut self, counter: &str, name: String) -> String {
        self.counters.step(counter);
        let anchor = self.new_anchor();
        self.cur = Some(CurLabel {
            value: self.counters.the(counter),
            counter: counter.to_string(),
            name,
            anchor: anchor.clone(),
        });
        anchor
    }

    fn bind_label(&mut self, key: &str) {
        let info = match &self.cur {
            Some(c) => LabelInfo {
                value: c.value.clone(),
                counter: c.counter.clone(),
                name: c.name.clone(),
                anchor: key.to_string(),
                target: c.anchor.clone(),
            },
            None => LabelInfo {
                value: String::new(),
                counter: String::new(),
                name: String::new(),
                anchor: key.to_string(),
                target: String::new(),
            },
        };
        self.labels.insert(key.to_string(), info);
    }

    fn begin_document(&mut self) {
        self.boxes.in_body = true;
        // class-dependent counters were set at \documentclass
        self.language.clone_from(&self.settings.language);
        self.settings
            .start_page_style
            .clone_from(&self.settings.page_style);
    }

    // ------------------------------------------------------------ list walking

    fn list(&mut self, ids: &[NodeId], out: &mut Vec<Node>) {
        let mut i = 0;
        while i < ids.len() {
            let id = ids[i];
            // beamer: material after `\mode<article>` (no group) is another mode's,
            // up to the next `\mode` (SPEC §5.10.2)
            if self.beamer_mode_skip() && self.ast.command_name(id) != Some("mode") {
                i += 1;
                continue;
            }
            if let Some(j) = self.beamer_mode_group(ids, i, out) {
                i = j;
                continue;
            }
            if self.ast.command_name(id) == Some("xspace") {
                if xspace_wants_space(self.ast, ids.get(i + 1).copied()) {
                    out.push(Node::Space);
                }
                i += 1;
                continue;
            }
            // TeX register syntax: `\count255=0`, `\parindent=0pt`, `\tolerance 1000`
            if let Some(name) = self.ast.command_name(id) {
                if is_register(name) {
                    let name = name.to_string();
                    let mut j = i + 1;
                    let mut value = String::new();
                    while j < ids.len() {
                        match self.ast.kind(ids[j]) {
                            NodeKind::Space if value.is_empty() || value.ends_with('=') => {}
                            NodeKind::Text(t) => {
                                let t = self.s(*t);
                                let ok = value.is_empty()
                                    || value.ends_with('=')
                                    || value
                                        .chars()
                                        .last()
                                        .is_some_and(|c| c.is_ascii_digit() || c == '.');
                                if !ok {
                                    break;
                                }
                                value.push_str(t);
                            }
                            _ => break,
                        }
                        j += 1;
                    }
                    if !value.is_empty() {
                        let v = value.trim_start_matches('=').trim().to_string();
                        if is_length_register(&name) {
                            out.push(Node::SetLength {
                                name: name.clone(),
                                value: LengthExpr(v),
                                add: false,
                            });
                        } else if let Some(n) = int_param(&name, &v) {
                            // integer parameters (\clubpenalty=10000): `#name` in sp
                            let value = LengthExpr(format!("{n}sp"));
                            let key = format!("#{name}");
                            if !self.boxes.in_body {
                                self.settings
                                    .lengths
                                    .push((key.clone(), value.clone(), false));
                            }
                            out.push(Node::SetLength {
                                name: key,
                                value,
                                add: false,
                            });
                        }
                        i = j;
                        continue;
                    }
                }
            }
            self.node(id, out);
            i += 1;
        }
    }

    fn push_text(&mut self, out: &mut Vec<Node>, t: &str) {
        let t = if Language::from_babel(&self.language).german_shorthands() {
            german_shorthands(t)
        } else {
            t.to_string()
        };
        if let Some(Node::Text(prev)) = out.last_mut() {
            prev.push_str(&t);
        } else {
            out.push(Node::Text(t));
        }
    }

    #[allow(clippy::too_many_lines)]
    fn node(&mut self, id: NodeId, out: &mut Vec<Node>) {
        let ast = self.ast;
        match ast.kind(id) {
            NodeKind::Root(c) => {
                let c = c.clone();
                self.list(&c, out);
            }
            NodeKind::Text(t) => {
                let t = ast.str(*t).to_string();
                self.push_text(out, &t);
            }
            NodeKind::Space => out.push(Node::Space),
            NodeKind::ParBreak => out.push(Node::ParBreak),
            NodeKind::Tilde => out.push(Node::Tie),
            NodeKind::Let(l) => {
                if ast.str(l.name) == "addcontentsline" {
                    // `\let\addcontentsline\@gobblethree` turns the entries off, a `\let` to
                    // any other macro (one that writes them) back on
                    self.toc_off = matches!(l.target, folio_syntax::ast::LetTarget::Command(t)
                        if ast.str(t).contains("gobble") || ast.str(t) == "relax");
                }
            }
            NodeKind::Comment(_)
            | NodeKind::Param { .. }
            | NodeKind::Closer(_)
            | NodeKind::BoolValue(_)
            | NodeKind::NoValue
            | NodeKind::AlignMark => {}
            NodeKind::Group(c) => {
                let c = c.clone();
                let mut inner = Vec::new();
                self.format_undo.push(Vec::new());
                self.list(&c, &mut inner);
                self.end_format_group();
                out.push(Node::Group(inner));
            }
            NodeKind::Math(m) => {
                self.beamer_scan_math(&m.body);
                if m.delim.is_display() {
                    out.push(Node::DisplayMath(MathEnv {
                        name: if m.delim == MathDelim::DoubleDollar {
                            "$$".into()
                        } else {
                            "\\[".into()
                        },
                        body: m.body.clone(),
                        numbers: vec![None],
                        align: false,
                    }));
                } else {
                    out.push(Node::Math {
                        body: m.body.clone(),
                        display: false,
                    });
                }
            }
            NodeKind::Command(c) => {
                let c = (**c).clone();
                self.command(id, &c, out);
            }
            NodeKind::Environment(e) => {
                let e = (**e).clone();
                self.environment(id, &e, out);
            }
            NodeKind::Conditional(c) => {
                // undecided conditionals (§4.4): take the else branch if there is one,
                // since documents usually guard optional material
                if let Some(b) = c.else_branch.clone() {
                    self.list(&b, out);
                }
            }
            NodeKind::Definition(d) => {
                let d = (**d).clone();
                self.definition(&d);
                // \renewcommand{\arraystretch}{f} is scoped like a length (SPEC §5.1)
                if self.s(d.name) == "arraystretch" {
                    let v = self.src(&d.body).trim().to_string();
                    if crate::keyval::parse_factor(&v).is_some() {
                        let value = LengthExpr(format!("{v}pt"));
                        if !self.boxes.in_body {
                            let n = "@arraystretch".to_string();
                            self.settings.lengths.push((n, value.clone(), false));
                        }
                        out.push(Node::SetLength {
                            name: "@arraystretch".into(),
                            value,
                            add: false,
                        });
                    }
                }
            }
            NodeKind::Assignment(a) => {
                let a = (**a).clone();
                self.assignment(&a, out);
            }
            NodeKind::VerbatimText(t) => out.push(Node::Verbatim {
                text: ast.str(*t).to_string(),
                listing: false,
                inline: false,
            }),
            NodeKind::Rows(r) => {
                let r = r.clone();
                self.list(&r, out);
            }
            NodeKind::Row(r) => {
                let cells = r.cells.clone();
                self.list(&cells, out);
            }
            NodeKind::Cell(c) => {
                let c = c.clone();
                self.list(&c, out);
            }
            NodeKind::MathChar { ch, .. } => self.push_text(out, &ch.to_string()),
            NodeKind::MathSymbol { .. } | NodeKind::Scripts(_) | NodeKind::LeftRight(_) => {
                out.push(Node::Math {
                    body: vec![id],
                    display: false,
                });
            }
        }
    }

    fn definition(&mut self, d: &folio_syntax::ast::Definition) {
        let name = self.s(d.name).to_string();
        if name == "addcontentsline" {
            self.toc_off = self.src(&d.body).trim().is_empty();
            return;
        }
        if folio_syntax::ast::native_redefinition(self.ast, &name, &d.body) {
            self.native_table_definition(&name, &d.body);
            return;
        }
        if list_level(&name).is_some() {
            // `\def\@listii{\leftmargin.. \topsep 2\p@ \@plus 1\p@ ..}`: the list
            // parameters of that level (SPEC §5.8)
            let src = self.src(&d.body);
            for (k, v) in list_def_params(&src) {
                let key = format!("{name}:{k}");
                self.settings.lengths.push((key, LengthExpr(v), false));
            }
            return;
        }
        if let Some(counter) = name.strip_prefix("the") {
            if self.counters.exists(counter) {
                let fmt = self.format_template(&d.body);
                if let Some(frame) = self.format_undo.last_mut() {
                    let old = self
                        .counters
                        .format_of(counter)
                        .unwrap_or_default()
                        .to_vec();
                    frame.push((counter.to_string(), old));
                }
                self.counters.set_format(counter, fmt);
                return;
            }
        }
        // value macros: \headrulewidth, \contentsname, \arraystretch, ...
        let val = self.src(&d.body);
        self.settings.names.insert(name, val);
    }

    /// Restores the `\thex` templates redefined in the group that ends.
    fn end_format_group(&mut self) {
        if let Some(frame) = self.format_undo.pop() {
            for (name, fmt) in frame.into_iter().rev() {
                self.counters.set_format(&name, fmt);
            }
        }
    }

    /// Parses a `\thex` body into a template.
    fn format_template(&self, body: &[NodeId]) -> Vec<FmtPart> {
        let mut out = Vec::new();
        for &id in body {
            match self.ast.kind(id) {
                NodeKind::Text(t) => out.push(FmtPart::Lit(self.s(*t).to_string())),
                NodeKind::Space => out.push(FmtPart::Lit(" ".into())),
                NodeKind::Command(c) => {
                    let n = self.s(c.name);
                    if let Some(st) = NumStyle::from_command(n) {
                        let ctr = self.arg_text(c.args.first()).unwrap_or_default();
                        out.push(FmtPart::Num(st, ctr));
                    } else if let Some(ctr) = n.strip_prefix("the") {
                        out.push(FmtPart::The(ctr.to_string()));
                    } else if n == "@arabic" {
                        // \@arabic\c@x
                    }
                }
                NodeKind::Group(g) => out.extend(self.format_template(g)),
                _ => {}
            }
        }
        out
    }

    fn assignment(&mut self, a: &folio_syntax::ast::Assignment, out: &mut Vec<Node>) {
        let target = self.s(a.target).to_string();
        let int_val = || -> Option<i64> {
            match a.parsed {
                Some(folio_syntax::ast::AssignValue::Int(i)) => Some(i),
                _ => None,
            }
        };
        let value_src = self.src(&a.value).trim().to_string();
        let int = int_val().or_else(|| self.eval_int(&value_src));
        match a.op {
            AssignOp::NewCounter => {
                let parent = if value_src.is_empty() {
                    None
                } else {
                    Some(value_src.as_str())
                };
                self.counters.new_counter(&target, parent);
            }
            AssignOp::SetCounter => {
                if target == "page" {
                    out.push(Node::SetPage(int.unwrap_or(1) as i32));
                } else if matches!(
                    target.as_str(),
                    "topnumber" | "bottomnumber" | "totalnumber" | "dbltopnumber"
                ) {
                    // float placement counts (floats.md §F.1), read by the page builder
                    let v = int.unwrap_or(0).to_string();
                    self.settings.names.insert(format!("c@{target}"), v);
                } else {
                    self.counters.set(&target, int.unwrap_or(0));
                }
            }
            AssignOp::AddToCounter => self.counters.add(&target, int.unwrap_or(0)),
            AssignOp::StepCounter => self.counters.step(&target),
            AssignOp::RefStepCounter => {
                let a = self.refstep(&target, String::new());
                out.push(Node::Anchor(a));
            }
            AssignOp::NewLength => {}
            AssignOp::SetLength | AssignOp::AddToLength => {
                let name = target.trim_start_matches('\\').to_string();
                let value = LengthExpr(value_src);
                let add = a.op == AssignOp::AddToLength;
                out.push(Node::SetLength {
                    name: name.clone(),
                    value: value.clone(),
                    add,
                });
                // only the preamble's values are document defaults (SPEC §5.1)
                if !self.boxes.in_body {
                    self.settings.lengths.push((name, value, add));
                }
            }
            AssignOp::SetToWidth | AssignOp::SetToHeight | AssignOp::SetToDepth => {}
        }
    }

    /// Evaluates an integer expression: a literal, `\value{c}`, or `\thec`.
    fn eval_int(&self, s: &str) -> Option<i64> {
        let s = s.trim();
        if let Ok(v) = s.parse::<i64>() {
            return Some(v);
        }
        if let Some(rest) = s.strip_prefix("\\value") {
            let c = keyval::strip_braces(rest);
            return Some(self.counters.get(c));
        }
        None
    }

    // ------------------------------------------------------------ commands

    #[allow(clippy::too_many_lines)]
    fn command(&mut self, id: NodeId, c: &Command, out: &mut Vec<Node>) {
        let name = self.s(c.name).to_string();
        let span = self.ast.span(id);
        let args = &c.args;
        let a = |i: usize| args.get(i);
        if self.beamer_command(id, &name, c, span, out) {
            return;
        }
        if self.boxes_command(id, &name, c, out) || self.bib_command(id, &name, c, out) {
            return;
        }
        if bib::is_cite_command(&name) {
            self.record_cites(c);
        }
        if self.color_command(&name, c, span, out)
            || self.listings_command(&name, c, out)
            || self.bookclass_command(&name, c, out)
        {
            return;
        }
        // font commands
        if let Some(decl) = text_font_command(&name) {
            let mut inner = vec![Node::Font(decl)];
            let body = self.conv_arg(a(0));
            inner.extend(body);
            if matches!(
                decl,
                FontDecl::Shape(Shape::Italic | Shape::Slanted) | FontDecl::Emph
            ) {
                inner.push(Node::ItalicCorr);
            }
            out.push(Node::Group(inner));
            return;
        }
        if let Some(decl) = font_declaration(&name) {
            out.push(Node::Font(decl));
            return;
        }
        if let Some(size) = Size::from_command(&name) {
            out.push(Node::Font(FontDecl::Size(size)));
            return;
        }
        if let Some(acc) = unicode_accent(&name) {
            let base = self.conv_arg(a(0));
            if let [Node::Text(t)] = base.as_slice() {
                let mut chars = t.chars();
                if let Some(b0) = chars.next() {
                    let rest: String = chars.collect();
                    let b0 = match b0 {
                        'ı' => 'i',
                        c => c,
                    };
                    if let Some(p) = compose(b0, acc) {
                        self.push_text(out, &format!("{p}{rest}"));
                        return;
                    }
                }
            }
            out.push(Node::Accent { accent: acc, base });
            return;
        }
        if let Some(t) = text_symbol(&name) {
            self.push_text(out, t);
            return;
        }
        if let Some(ctr) = name.strip_prefix("the") {
            if self.counters.exists(ctr) && ctr != "page" {
                let v = self.counters.the(ctr);
                self.push_text(out, &v);
                return;
            }
        }
        if let Some(sp) =
            hspace_of(&name).filter(|_| !matches!(name.as_str(), "quad" | "qquad" | "enskip"))
        {
            out.push(Node::Kern(LengthExpr(sp.into())));
            return;
        }
        match name.as_str() {
            // ---- preamble
            "documentclass" => self.document_class(c, self.ast.span(id)),
            "usepackage" | "RequirePackage" => {
                let opts = self.arg_text(a(0)).unwrap_or_default();
                let names = self.arg_text(a(1)).unwrap_or_default();
                for p in names.split(',') {
                    let p = p.trim();
                    if p.is_empty() {
                        continue;
                    }
                    let o: Vec<String> = keyval::pairs(&opts)
                        .into_iter()
                        .map(|(k, v)| if v.is_empty() { k } else { format!("{k}={v}") })
                        .collect();
                    self.load_package(p, o, span);
                }
            }
            "title" => self.title.title = Some(self.conv_arg(a(1))),
            // ---- ICML's style (SPEC §5.7)
            "icmltitle" => {
                let t = self.conv_arg(a(0));
                if !self.settings.fancy.head.iter().any(|(k, _)| k == "C") {
                    self.icml_running_title(t.clone());
                }
                let rule = || Node::Rule {
                    raise: None,
                    width: LengthExpr(String::new()),
                    height: LengthExpr("1pt".into()),
                };
                let vs = |l: &str| Node::VSpace {
                    len: LengthExpr(l.into()),
                    star: false,
                };
                out.push(Node::PageStyle {
                    style: "plain".into(),
                    this_page: true,
                });
                out.push(Node::ParBreak);
                // {\center\baselineskip 18pt ..}: the center's \topsep + \partopsep
                out.push(vs("4.98pt"));
                out.push(rule());
                out.push(vs("0.25in"));
                let mut g = vec![
                    Node::Par(ParDecl::Centering),
                    Node::Font(FontDecl::Size(Size::Large2)),
                    Node::Font(FontDecl::Series(Series::Bold)),
                    Node::SetLength {
                        name: "baselineskip".into(),
                        value: LengthExpr("18pt".into()),
                        add: false,
                    },
                ];
                g.extend(t);
                g.push(Node::ParBreak);
                out.push(Node::Group(g));
                out.push(vs("0.22in"));
                out.push(rule());
                out.push(vs("0.3in"));
            }
            "icmltitlerunning" => {
                let t = self.conv_arg(a(0));
                self.icml_running_title(t);
            }
            "icmlsetsymbol" => {
                let k = self.arg_text(a(0)).unwrap_or_default();
                let v = self.arg_text(a(1)).unwrap_or_default();
                self.icml.symbols.push((k, v));
            }
            "icmlauthor" => {
                let show = self.settings.names.contains_key("@icmlshow");
                let keys: Vec<String> = self
                    .arg_text(a(1))
                    .unwrap_or_default()
                    .split(',')
                    .map(|k| k.trim().to_string())
                    .filter(|k| !k.is_empty())
                    .collect();
                let (name, keys) = if show {
                    (self.conv_arg(a(0)), keys)
                } else if self.icml.anon_done {
                    return;
                } else {
                    self.icml.anon_done = true;
                    (words_nodes("Anonymous Authors"), vec!["@anon".to_string()])
                };
                let mut g = vec![Node::Font(FontDecl::Series(Series::Bold))];
                g.extend(name);
                out.push(Node::Group(g));
                out.push(Node::Kern(LengthExpr("0.16667em".into())));
                for k in keys {
                    let mark =
                        if let Some((_, sym)) = self.icml.symbols.iter().find(|(s, _)| *s == k) {
                            sym.clone()
                        } else {
                            if !self.icml.order.contains(&k) {
                                self.icml.order.push(k.clone());
                            }
                            let n = self.icml.order.iter().position(|x| *x == k).unwrap_or(0);
                            (n + 1).to_string()
                        };
                    out.push(Node::Box {
                        kind: BoxKind::Sup,
                        body: vec![Node::Text(mark), Node::Kern(LengthExpr("0.16667em".into()))],
                    });
                }
                out.push(Node::Space);
            }
            "icmlaffiliation" => {
                let k = self.arg_text(a(0)).unwrap_or_default();
                let v = self.conv_arg(a(1));
                self.icml.names.push((k, v));
            }
            "icmlcorrespondingauthor" => {
                let mut n = self.conv_arg(a(0));
                n.push(Node::Space);
                n.push(Node::Text(format!(
                    "\u{F03C}{}\u{F03E}",
                    self.arg_text(a(1)).unwrap_or_default()
                )));
                self.icml.corresp.push(n);
            }
            "icmlEqualContribution" => {
                out.push(Node::Box {
                    kind: BoxKind::Sup,
                    body: vec![Node::Text("*".into())],
                });
                out.extend(words_nodes("Equal contribution "));
            }
            "printAffiliationsAndNotice" => {
                let show = self.settings.names.contains_key("@icmlshow");
                let mut body = Vec::new();
                if show {
                    body.extend(self.conv_arg(a(0)));
                }
                if show {
                    for (i, k) in self.icml.order.clone().iter().enumerate() {
                        body.push(Node::Box {
                            kind: BoxKind::Sup,
                            body: vec![Node::Text((i + 1).to_string())],
                        });
                        match self.icml.names.iter().find(|(n, _)| n == k) {
                            Some((_, t)) => body.extend(t.clone()),
                            None => {
                                body.extend(words_nodes("AUTHORERR: Missing \\icmlaffiliation."));
                            }
                        }
                        body.push(Node::Space);
                    }
                } else {
                    body.push(Node::Box {
                        kind: BoxKind::Sup,
                        body: vec![Node::Text("1".into())],
                    });
                    body.extend(words_nodes(
                        "Anonymous Institution, Anonymous City, Anonymous Region, Anonymous Country",
                    ));
                }
                while matches!(body.last(), Some(Node::Space)) {
                    body.pop();
                }
                body.push(Node::Text(".".into()));
                body.push(Node::Space);
                body.extend(words_nodes("Correspondence to:"));
                body.push(Node::Space);
                if show {
                    for (i, c) in self.icml.corresp.clone().into_iter().enumerate() {
                        if i > 0 {
                            body.push(Node::Text(",".into()));
                            body.push(Node::Space);
                        }
                        body.extend(c);
                    }
                } else {
                    body.extend(words_nodes(
                        "Anonymous Author \u{F03C}anon.email@domain.com\u{F03E}",
                    ));
                }
                body.push(Node::Text(".".into()));
                body.push(Node::LineBreak {
                    space: None,
                    star: false,
                });
                let notice = self
                    .settings
                    .names
                    .get("@icmlnotice")
                    .cloned()
                    .unwrap_or_default();
                body.extend(words_nodes(&notice));
                out.push(Node::Footnote {
                    mark: String::new(),
                    body,
                    minipage: false,
                });
            }
            "icmlkeywords" | "todostyle" | "presetkeys" | "listoftodos" => {}
            "STATE" | "REQUIRE" | "ENSURE" | "RETURN" | "ENDIF" | "ENDFOR" | "ENDWHILE"
            | "ENDLOOP" | "ELSE" | "LOOP" | "IF" | "ELSIF" | "FOR" | "FORALL" | "WHILE"
            | "REPEAT" | "UNTIL" | "PRINT" => {
                // algorithmic's statements: a new line with the keyword in bold
                let kw = match name.as_str() {
                    "STATE" => "",
                    "REQUIRE" => "Require:",
                    "ENSURE" => "Ensure:",
                    "RETURN" => "return",
                    "ENDIF" => "end if",
                    "ENDFOR" => "end for",
                    "ENDWHILE" => "end while",
                    "ENDLOOP" => "end loop",
                    "ELSE" => "else",
                    "LOOP" => "loop",
                    "IF" => "if",
                    "ELSIF" => "else if",
                    "FOR" => "for",
                    "FORALL" => "for all",
                    "WHILE" => "while",
                    "REPEAT" => "repeat",
                    "UNTIL" => "until",
                    _ => "print",
                };
                out.push(Node::ParBreak);
                out.push(Node::NoIndent);
                if !kw.is_empty() {
                    let mut g = vec![Node::Font(FontDecl::Series(Series::Bold))];
                    g.extend(words_nodes(kw));
                    out.push(Node::Group(g));
                    out.push(Node::Space);
                }
                if matches!(
                    name.as_str(),
                    "IF" | "ELSIF" | "FOR" | "FORALL" | "WHILE" | "UNTIL"
                ) {
                    out.extend(self.conv_arg(a(0)));
                    let then = match name.as_str() {
                        "IF" | "ELSIF" => " then",
                        "UNTIL" => "",
                        _ => " do",
                    };
                    if !then.is_empty() {
                        out.push(Node::Space);
                        let mut g = vec![Node::Font(FontDecl::Series(Series::Bold))];
                        g.extend(words_nodes(then.trim()));
                        out.push(Node::Group(g));
                    }
                }
            }
            "COMMENT" => {
                out.push(Node::HFill(1));
                out.push(Node::Text("\u{25b7}".into()));
                out.push(Node::Space);
                out.extend(self.conv_arg(a(0)));
            }
            "todo" | "missingfigure" => {
                self.warn_once(
                    "todonotes",
                    span,
                    "todonotes' notes are not drawn (SPEC §5.8)".into(),
                );
            }
            // ---- native class modules (SPEC §5.7): title-block data
            "institute" | "address" | "affiliation" | "altaffiliation" => {
                let arg = c
                    .args
                    .iter()
                    .rev()
                    .find(|x| matches!(x.value, ArgValue::Nodes(_)));
                let nodes = self.conv_arg(arg);
                let who = if name == "institute" {
                    usize::MAX
                } else {
                    self.title.authors.len().saturating_sub(1)
                };
                self.title.affils.push((who, nodes));
            }
            "institution" | "department" | "streetaddress" | "city" | "state" | "postcode"
            | "country" => {
                out.extend(self.conv_arg(c.args.last()));
                out.push(Node::LineBreak {
                    space: None,
                    star: false,
                });
            }
            "IEEEauthorblockN" | "IEEEauthorblockA" => {
                let body = self.conv_arg(a(0));
                if name == "IEEEauthorblockA" {
                    out.push(Node::Group(
                        std::iter::once(Node::Font(FontDecl::Size(Size::Normal)))
                            .chain(body)
                            .collect(),
                    ));
                } else {
                    out.extend(body);
                }
                out.push(Node::LineBreak {
                    space: None,
                    star: false,
                });
            }
            "keywords" if self.settings.class_style.module.is_some() => {
                self.title.keywords = Some(self.conv_arg(a(0)));
            }
            "email"
            | "orcid"
            | "orcidID"
            | "inst"
            | "ead"
            | "homepage"
            | "ccsdesc"
            | "settopmatter"
            | "setcopyright"
            | "acmConference"
            | "acmBooktitle"
            | "acmDOI"
            | "acmISBN"
            | "acmPrice"
            | "acmYear"
            | "copyrightyear"
            | "acmJournal"
            | "acmVolume"
            | "acmNumber"
            | "acmArticle"
            | "acmMonth"
            | "acmSubmissionID"
            | "received"
            | "Description"
            | "titlerunning"
            | "authorrunning"
            | "journal"
            | "tnoteref"
            | "fnref"
            | "corref"
            | "cortext"
            | "fntext"
            | "tnotetext"
            | "authornote"
            | "authornotemark"
            | "pacs"
            | "preprint"
            | "noaffiliation"
            | "IEEEoverridecommandlockouts"
            | "IEEEpeerreviewmaketitle"
            | "IEEEmembership"
            | "authorsaddresses"
            | "shortauthors"
            | "citestyle"
            | "acmBadge"
                if self.settings.class_style.module.is_some() =>
            {
                if name == "inst" {
                    let t = self.conv_arg(a(0));
                    out.push(Node::Group(t));
                }
                if name == "acmSubmissionID" {
                    let id = self.arg_text(a(0)).unwrap_or_default();
                    self.settings.names.insert("@acmSubmissionID".into(), id);
                }
            }
            "author"
                if matches!(
                    self.settings.class_style.title,
                    crate::classes::TitleKind::Acm
                        | crate::classes::TitleKind::Revtex
                        | crate::classes::TitleKind::Els
                ) =>
            {
                // one \author per author (acmart, revtex, elsarticle)
                let nodes = self.conv_arg(a(1));
                self.title.authors.push(nodes);
            }
            "author" => {
                let ids = match a(1).map(|x| &x.value) {
                    Some(ArgValue::Nodes(n)) => n.clone(),
                    _ => Vec::new(),
                };
                let mut authors = Vec::new();
                let mut cur: Vec<NodeId> = Vec::new();
                for id in ids {
                    if self.ast.command_name(id) == Some("and") {
                        authors.push(std::mem::take(&mut cur));
                    } else {
                        cur.push(id);
                    }
                }
                authors.push(cur);
                self.title.authors = authors
                    .into_iter()
                    .map(|ids| {
                        let mut o = Vec::new();
                        self.list(&ids, &mut o);
                        o
                    })
                    .collect();
            }
            "date" => self.title.date = Some(self.conv_arg(a(0))),
            "thanks" => {
                let t = self.conv_arg(a(0));
                self.title.thanks.push(t);
            }
            "maketitle" => {
                out.push(Node::TitleBlock(Box::new(self.title.clone())));
            }
            "newtheorem" => {
                let star = matches!(a(0).map(|x| &x.value), Some(ArgValue::Bool(true)));
                let env = self.arg_text(a(1)).unwrap_or_default();
                let shared = self.arg_text(a(2)).filter(|s| !s.is_empty());
                let title = self.arg_text(a(3)).unwrap_or_default();
                let within = self.arg_text(a(4)).filter(|s| !s.is_empty());
                let counter = if star {
                    None
                } else if let Some(sh) = shared {
                    Some(sh)
                } else {
                    if !self.counters.exists(&env) {
                        match &within {
                            Some(w) => self.counters.within(&env, w),
                            None => self.counters.new_counter(&env, None),
                        }
                    }
                    Some(env.clone())
                };
                self.theorems.insert(
                    env,
                    TheoremDef {
                        counter,
                        title,
                        style: self.theorem_style.clone(),
                    },
                );
            }
            "theoremstyle" => self.theorem_style = self.arg_text(a(0)).unwrap_or_default(),
            "numberwithin" | "counterwithin" => {
                let (x, p) = (
                    self.arg_text(a(a_off(args))),
                    self.arg_text(a(a_off(args) + 1)),
                );
                if let (Some(x), Some(p)) = (x, p) {
                    self.counters.within(&x, &p);
                }
            }
            "setlist" => {
                let which = self.arg_text(a(1)).unwrap_or_default();
                let keys = self.arg_src(a(2)).unwrap_or_default();
                let (names, level) = match which.split_once(',') {
                    Some((n, l)) => (n.trim().to_string(), l.trim().parse().ok()),
                    None => (which.trim().to_string(), None),
                };
                for n in names.split(',') {
                    self.list_defaults
                        .keys
                        .push((n.trim().to_string(), level, keys.clone()));
                }
            }
            "newlist" | "renewlist" => {
                let nm = self.arg_text(a(0)).unwrap_or_default();
                let ty = self.arg_text(a(1)).unwrap_or_default();
                let depth = self
                    .arg_text(a(2))
                    .and_then(|d| d.parse().ok())
                    .unwrap_or(1);
                let kind = match ty.trim_end_matches('*') {
                    "enumerate" => ListKind::Enumerate,
                    "description" => ListKind::Description,
                    _ => ListKind::Itemize,
                };
                for l in 1..=depth.min(4) {
                    let cname = format!("{nm}{}", crate::counters::roman(i64::from(l)));
                    if !self.counters.exists(&cname) {
                        self.counters.new_counter(&cname, None);
                    }
                }
                self.new_lists.insert(nm, (kind, depth));
            }
            "newcolumntype" => {
                let key = self.arg_text(a(0)).unwrap_or_default();
                let n = self
                    .arg_text(a(1))
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
                if let (Some(k), Some(ArgValue::Nodes(body))) =
                    (key.chars().next(), a(2).map(|x| &x.value))
                {
                    self.column_types.insert(k, (n, body.clone()));
                }
            }
            "graphicspath" => {
                let s = self.arg_src(a(0)).unwrap_or_default();
                let mut depth = 0;
                let mut cur = String::new();
                for ch in s.chars() {
                    match ch {
                        '{' => {
                            depth += 1;
                            if depth == 1 {
                                cur.clear();
                            }
                        }
                        '}' => {
                            depth -= 1;
                            if depth == 0 {
                                self.settings.graphics_path.push(cur.clone());
                            }
                        }
                        _ => cur.push(ch),
                    }
                }
            }
            "geometry" => {
                let s = self.arg_src(a(0)).unwrap_or_default();
                self.settings.geometry.extend(keyval::pairs(&s));
            }
            "newgeometry" => {
                let s = self.arg_src(a(0)).unwrap_or_default();
                out.push(Node::Geometry(Some(s)));
            }
            "restoregeometry" => out.push(Node::Geometry(None)),
            "hypersetup" => {
                let s = self.arg_src(a(0)).unwrap_or_default();
                for (k, v) in keyval::pairs(&s) {
                    self.settings.pdf_info.insert(k, v);
                }
            }
            "pagestyle" => {
                let st = self.arg_text(a(0)).unwrap_or_default();
                self.settings.page_style.clone_from(&st);
                out.push(Node::PageStyle {
                    style: st,
                    this_page: false,
                });
            }
            "thispagestyle" => out.push(Node::PageStyle {
                style: self.arg_text(a(0)).unwrap_or_default(),
                this_page: true,
            }),
            "pagenumbering" => {
                out.push(Node::PageNumbering(self.arg_text(a(0)).unwrap_or_default()));
            }
            "fancyhead" | "fancyfoot" | "lhead" | "chead" | "rhead" | "lfoot" | "cfoot"
            | "rfoot" | "fancyhf" => self.fancy(&name, c),
            "frenchspacing" => self.settings.french_spacing = true,
            "nonfrenchspacing" => self.settings.french_spacing = false,
            "flushbottom" => self.settings.flush_bottom = Some(true),
            "raggedbottom" => self.settings.flush_bottom = Some(false),
            "selectlanguage" => {
                let l = self.arg_text(a(0)).unwrap_or_default();
                self.language.clone_from(&l);
                out.push(Node::Language(l));
            }
            "foreignlanguage" => {
                let l = self.arg_text(a(1)).unwrap_or_default();
                let saved = std::mem::replace(&mut self.language, l.clone());
                let body = self.conv_arg(a(2));
                self.language = saved.clone();
                let mut g = vec![Node::Language(l)];
                g.extend(body);
                g.push(Node::Language(saved));
                out.push(Node::Group(g));
            }
            "today" => {
                let t = today(&self.language, self.opts.today);
                self.push_text(out, &t);
            }
            "LaTeX" | "LaTeXe" => out.push(Node::Logo(Logo::LaTeX)),
            "TeX" => out.push(Node::Logo(Logo::TeX)),
            // IEEEtran's `\appendices` is `\appendix` (its "Appendix A" headings aside)
            "appendix" | "appendices" => {
                self.appendix = true;
                if self.class.has_chapters() {
                    self.counters.set("chapter", 0);
                    self.counters.set_format(
                        "chapter",
                        vec![FmtPart::Num(NumStyle::AlphUpper, "chapter".into())],
                    );
                } else {
                    self.counters.set("section", 0);
                    self.counters.set("subsection", 0);
                    self.counters.set_format(
                        "section",
                        vec![FmtPart::Num(NumStyle::AlphUpper, "section".into())],
                    );
                }
            }
            "frontmatter" => {
                self.mainmatter = false;
                out.push(Node::ClearPage { double: true });
                out.push(Node::PageNumbering("roman".into()));
            }
            "mainmatter" => {
                self.mainmatter = true;
                out.push(Node::ClearPage { double: true });
                out.push(Node::PageNumbering("arabic".into()));
            }
            "backmatter" => {
                self.mainmatter = false;
                out.push(Node::ClearPage { double: true });
            }
            "part" | "chapter" | "section" | "subsection" | "subsubsection" | "paragraph"
            | "subparagraph" => self.heading(&name, c, out),
            "tableofcontents" => out.push(Node::ListOf(ListOf::Contents)),
            "listoffigures" => out.push(Node::ListOf(ListOf::Figures)),
            "listoftables" => out.push(Node::ListOf(ListOf::Tables)),
            "addcontentsline" => {
                let list = match self.arg_text(a(0)).as_deref() {
                    Some("lof") => ListOf::Figures,
                    Some("lot") => ListOf::Tables,
                    _ => ListOf::Contents,
                };
                let level = match self.arg_text(a(1)).as_deref() {
                    Some("part") => -1,
                    Some("chapter") => 0,
                    Some("section" | "figure" | "table") => 1,
                    Some("subsection") => 2,
                    _ => 3,
                };
                let title = self.conv_arg(a(2));
                let anchor = self.new_anchor();
                out.push(Node::Anchor(anchor.clone()));
                self.toc.push(TocEntry {
                    list,
                    level,
                    number: String::new(),
                    plain: crate::tree::plain_text(&title),
                    title,
                    anchor,
                });
            }
            "label" => {
                let key = self.arg_text(a(0)).unwrap_or_default();
                if self.in_float.is_some() && !self.float_has_caption {
                    self.float_pending_labels.push((key.clone(), span));
                } else {
                    self.bind_label(&key);
                }
                out.push(Node::Label(key));
            }
            "ref" | "pageref" | "eqref" | "autoref" | "cref" | "Cref" | "cpageref" | "Cpageref"
            | "crefrange" | "Crefrange" | "namecref" | "nameCref" | "labelcref" | "nameref"
            | "Autoref" | "vref" => {
                let kind = match name.as_str() {
                    "pageref" => RefKind::PageRef,
                    "eqref" => RefKind::EqRef,
                    "autoref" | "Autoref" => RefKind::AutoRef,
                    "cref" => RefKind::Cref,
                    "Cref" => RefKind::CrefCap,
                    "cpageref" | "Cpageref" => RefKind::CPageRef,
                    "crefrange" | "Crefrange" => RefKind::CrefRange,
                    "namecref" | "nameCref" => RefKind::NameCref,
                    "labelcref" => RefKind::LabelCref,
                    "nameref" => RefKind::NameRef,
                    _ => RefKind::Ref,
                };
                let mut keys = Vec::new();
                for arg in args {
                    if matches!(arg.shape, ArgShape::Brace) {
                        if let Some(t) = self.arg_text(Some(arg)) {
                            keys.extend(t.split(',').map(|k| k.trim().to_string()));
                        }
                    }
                }
                out.push(Node::Ref {
                    kind,
                    keys,
                    text: None,
                });
            }
            "hyperref" => {
                let key = self.arg_text(a(0)).unwrap_or_default();
                let body = self.conv_arg(args.last());
                if key.is_empty() {
                    out.push(Node::Group(body));
                } else {
                    out.push(Node::Ref {
                        kind: RefKind::Ref,
                        keys: vec![key],
                        text: Some(body),
                    });
                }
            }
            "footnote" => {
                let mark_arg = self.arg_text(a(0)).filter(|s| !s.is_empty());
                let (ctr, mp) = if self.in_minipage > 0 {
                    ("mpfootnote", true)
                } else {
                    ("footnote", false)
                };
                let mark = if let Some(n) = mark_arg.and_then(|s| s.parse::<i64>().ok()) {
                    if mp {
                        NumStyle::Alph.format(n)
                    } else {
                        n.to_string()
                    }
                } else {
                    self.counters.step(ctr);
                    self.counters.the(ctr)
                };
                let saved = self.cur.clone();
                let body = self.conv_arg(a(1));
                self.cur = saved;
                out.push(Node::Footnote {
                    mark,
                    body,
                    minipage: mp,
                });
            }
            "footnotemark" => {
                self.counters.step("footnote");
                out.push(Node::FootnoteMark(self.counters.the("footnote")));
            }
            "footnotetext" => {
                let body = self.conv_arg(a(1));
                out.push(Node::Footnote {
                    mark: self.counters.the("footnote"),
                    body,
                    minipage: false,
                });
            }
            "url" | "nolinkurl" | "path" => {
                let u = self.arg_text(a(0)).unwrap_or_default();
                if name == "url" {
                    out.push(Node::Link {
                        target: u.clone(),
                        body: vec![Node::Url(u)],
                    });
                } else {
                    out.push(Node::Url(u));
                }
            }
            "doi" => {
                // natbib's .bbl `\doi` (`doi: \begingroup\urlstyle{rm}\Url`): the
                // identifier verbatim; doi.sty links it to https://doi.org/ (SPEC §7.1)
                let u = self.arg_text(a(0)).unwrap_or_default();
                out.push(Node::Text("doi:".into()));
                out.push(Node::Space);
                let text = Node::Group(vec![Node::Text(u.clone())]);
                if self.settings.packages.contains_key("doi") {
                    out.push(Node::Link {
                        target: format!("https://doi.org/{u}"),
                        body: vec![text],
                    });
                } else {
                    out.push(text);
                }
            }
            "href" => {
                let u = self.arg_text(a(1)).unwrap_or_default();
                let body = self.conv_arg(a(2));
                out.push(Node::Link { target: u, body });
            }
            "hyperlink" => {
                let t = self.arg_text(a(0)).unwrap_or_default();
                let body = self.conv_arg(a(1));
                out.push(Node::Link {
                    target: format!("#{t}"),
                    body,
                });
            }
            "hypertarget" => {
                let t = self.arg_text(a(0)).unwrap_or_default();
                out.push(Node::Anchor(t));
                let body = self.conv_arg(a(1));
                out.push(Node::Group(body));
            }
            "texorpdfstring" => {
                let body = self.conv_arg(a(0));
                out.extend(body);
            }
            "includegraphics" => {
                let opts = self.arg_src(a(1)).unwrap_or_default();
                let path = self.arg_text(args.last()).unwrap_or_default();
                out.push(Node::Image {
                    path,
                    opts: keyval::pairs(&opts),
                });
            }
            "caption" => {
                if !self.beamer_caption(c, out) {
                    self.caption(c, out);
                }
            }
            "subref" => {
                let key = self.arg_text(args.last()).unwrap_or_default();
                out.push(Node::Ref {
                    kind: RefKind::SubRef,
                    keys: vec![key],
                    text: None,
                });
            }
            "cite" | "citep" | "citet" | "citeauthor" | "citeyear" | "citealt" | "citealp"
            | "textcite" | "parencite" | "autocite" | "fullcite" | "Citet" | "Citep"
            | "citenum" | "nocite" => {
                if name == "nocite" {
                    return;
                }
                let mut keys = Vec::new();
                let mut opts = Vec::new();
                for arg in args {
                    match arg.shape {
                        ArgShape::Brace => {
                            if let Some(t) = self.arg_text(Some(arg)) {
                                keys.extend(t.split(',').map(|k| k.trim().to_string()));
                            }
                        }
                        ArgShape::Bracket => {
                            if matches!(arg.value, ArgValue::Nodes(_)) {
                                opts.push(self.conv_arg(Some(arg)));
                            }
                        }
                        _ => {}
                    }
                }
                let notes = match opts.len() {
                    0 => (None, None),
                    1 => (None, opts.pop()),
                    _ => {
                        let post = opts.pop();
                        (opts.pop(), post)
                    }
                };
                out.push(Node::Cite {
                    cmd: name.clone(),
                    keys,
                    notes,
                });
            }
            // ---- spacing and breaking
            "\\" | "newline" | "tabularnewline" | "linebreak" => {
                if name == "linebreak" {
                    out.push(Node::Penalty(-10_000));
                    return;
                }
                let star = matches!(a(0).map(|x| &x.value), Some(ArgValue::Bool(true)));
                let space = self.arg_src(a(1)).filter(|s| !s.is_empty()).map(LengthExpr);
                out.push(Node::LineBreak { space, star });
            }
            "par" | "endgraf" => out.push(Node::ParBreak),
            "sloppy" | "fussy" => {
                let value = LengthExpr(if name == "sloppy" {
                    "1".into()
                } else {
                    "0".into()
                });
                if !self.boxes.in_body {
                    // a preamble \sloppy (neurips_2026.sty) is the document default
                    let n = "@sloppy".to_string();
                    self.settings.lengths.push((n, value.clone(), false));
                }
                out.push(Node::SetLength {
                    name: "@sloppy".into(),
                    value,
                    add: false,
                });
            }
            "noindent" => out.push(Node::NoIndent),
            "indent" => out.push(Node::Indent),
            " " => out.push(Node::ControlSpace),
            "@" => out.push(Node::SpaceFactor(3000)),
            "/" => out.push(Node::ItalicCorr),
            "-" => out.push(Node::Text("\u{ad}".into())),
            "nobreak" | "nolinebreak" => out.push(Node::Penalty(10_000)),
            "allowbreak" => out.push(Node::Penalty(0)),
            "hspace" => {
                let star = matches!(a(0).map(|x| &x.value), Some(ArgValue::Bool(true)));
                let len = self.arg_src(a(1)).unwrap_or_default();
                out.push(Node::HSpace {
                    len: LengthExpr(len),
                    star,
                });
            }
            "vspace" => {
                let star = matches!(a(0).map(|x| &x.value), Some(ArgValue::Bool(true)));
                let len = self.arg_src(a(1)).unwrap_or_default();
                out.push(Node::VSpace {
                    len: LengthExpr(len),
                    star,
                });
            }
            "addvspace" | "vskip" => {
                // `\vskip` as the expander rewrites it carries `\vspace`'s arguments
                let len = self
                    .arg_src(a(if name == "addvspace" { 0 } else { 1 }))
                    .unwrap_or_default();
                out.push(Node::VSkip {
                    len: LengthExpr(len),
                    add: name == "addvspace",
                });
            }
            "smallskip" => out.push(Node::VSpace {
                len: LengthExpr("3pt plus 1pt minus 1pt".into()),
                star: false,
            }),
            "medskip" => out.push(Node::VSpace {
                len: LengthExpr("6pt plus 2pt minus 2pt".into()),
                star: false,
            }),
            "bigskip" => out.push(Node::VSpace {
                len: LengthExpr("12pt plus 4pt minus 4pt".into()),
                star: false,
            }),
            "hfill" => out.push(Node::HFill(2)),
            "hfil" => out.push(Node::HFill(1)),
            "hss" => out.push(Node::HFill(3)),
            "dotfill" | "hrulefill" => out.push(Node::HFill(2)),
            "vfill" | "vfil" => out.push(Node::VFill),
            "newpage" | "pagebreak" => out.push(Node::NewPage),
            "clearpage" => out.push(Node::ClearPage { double: false }),
            "FloatBarrier" => out.push(Node::FloatBarrier),
            "cleardoublepage" => out.push(Node::ClearPage { double: true }),
            "twocolumn" => {
                let top = match a(0).map(|x| &x.value) {
                    Some(ArgValue::Nodes(_)) => self.conv_arg(a(0)),
                    _ => Vec::new(),
                };
                out.push(Node::Columns { n: 2, top });
            }
            "onecolumn" => out.push(Node::Columns {
                n: 1,
                top: Vec::new(),
            }),
            "centering" => out.push(Node::Par(ParDecl::Centering)),
            "raggedright" => out.push(Node::Par(ParDecl::RaggedRight)),
            "raggedleft" => out.push(Node::Par(ParDecl::RaggedLeft)),
            "markboth" => {
                let l = self.arg_text(a(0)).unwrap_or_default();
                let r = self.arg_text(a(1)).unwrap_or_default();
                out.push(Node::Mark {
                    left: Some(l),
                    right: r,
                });
            }
            "markright" => out.push(Node::Mark {
                left: None,
                right: self.arg_text(a(0)).unwrap_or_default(),
            }),
            // ---- boxes
            "mbox" | "hbox" | "text" => {
                let body = self.conv_arg(a(0));
                out.push(Node::Box {
                    kind: BoxKind::Make {
                        width: None,
                        pos: 'c',
                    },
                    body,
                });
            }
            "makebox" | "framebox" => {
                let width = self.arg_src(a(0)).filter(|s| !s.is_empty()).map(LengthExpr);
                let pos = self
                    .arg_text(a(1))
                    .and_then(|s| s.chars().next())
                    .unwrap_or('c');
                let body = self.conv_arg(a(2));
                if name == "framebox" {
                    out.push(Node::Box {
                        kind: BoxKind::Frame,
                        body: vec![Node::Box {
                            kind: BoxKind::Make { width, pos },
                            body,
                        }],
                    });
                } else {
                    out.push(Node::Box {
                        kind: BoxKind::Make { width, pos },
                        body,
                    });
                }
            }
            "fbox" => {
                let body = self.conv_arg(a(0));
                out.push(Node::Box {
                    kind: BoxKind::Frame,
                    body,
                });
            }
            "raisebox" => {
                let d = self.arg_src(a(0)).unwrap_or_default();
                let body = self.conv_arg(args.last());
                out.push(Node::Box {
                    kind: BoxKind::Raise(LengthExpr(d)),
                    body,
                });
            }
            "begingroup" => self.format_undo.push(Vec::new()),
            "endgroup" => self.end_format_group(),
            "enlargethispage" => {
                let len = self.arg_src(a(1)).unwrap_or_default();
                out.push(Node::EnlargePage(LengthExpr(len)));
            }
            "vbox" | "vtop" => {
                let body = self.conv_arg(a(0));
                out.push(Node::Box {
                    kind: BoxKind::VBox {
                        top: name == "vtop",
                    },
                    body,
                });
            }
            "parbox" => {
                let pos = self
                    .arg_text(a(0))
                    .and_then(|s| s.chars().next())
                    .unwrap_or('c');
                let w = self
                    .arg_src(args.get(args.len().saturating_sub(2)))
                    .unwrap_or_default();
                let body = self.conv_arg(args.last());
                out.push(Node::Box {
                    kind: BoxKind::Par {
                        width: LengthExpr(w),
                        pos,
                        minipage: false,
                    },
                    body,
                });
            }
            "scalebox" => {
                // \scalebox{h}[v]{..} (SPEC §6.1)
                let f = |s: Option<String>| {
                    (s.and_then(|s| s.trim().parse::<f64>().ok()).unwrap_or(1.0) * 1000.0) as i32
                };
                let h = f(self.arg_text(a(0)));
                let v = match a(1).map(|x| &x.value) {
                    Some(ArgValue::Nodes(_)) => f(self.arg_text(a(1))),
                    _ => h,
                };
                let body = self.conv_arg(args.last());
                out.push(Node::Box {
                    kind: BoxKind::Scale(h, v),
                    body,
                });
            }
            "reflectbox" => {
                let body = self.conv_arg(args.last());
                out.push(Node::Box {
                    kind: BoxKind::Scale(-1000, 1000),
                    body,
                });
            }
            "makecell" | "thead" | "makehead" => {
                // makecell: the lines stacked and centred (`[pos]`: t, b or c; SPEC §5.8);
                // \thead in \theadfont (\footnotesize)
                let pos = self
                    .arg_text(a(0))
                    .and_then(|s| s.chars().find(|c| matches!(c, 't' | 'b' | 'c')))
                    .unwrap_or('c');
                let mut body = self.conv_arg(args.last());
                if name != "makecell" {
                    body.insert(0, Node::Font(FontDecl::Size(Size::Footnote)));
                }
                out.push(Node::Box {
                    kind: BoxKind::Stack(pos),
                    body,
                });
            }
            "theadfont" | "cellalign" | "theadalign" | "makegapedcells" | "nomakegapedcells"
            | "setcellgapes" | "theadset" | "cellset" | "Xhline" | "Xcline" => {}
            "shortstack" => {
                let pos = self
                    .arg_text(a(0))
                    .and_then(|s| s.trim().chars().next())
                    .unwrap_or('c');
                let body = self.conv_arg(args.last());
                out.push(Node::Box {
                    kind: BoxKind::Stack(pos),
                    body,
                });
            }
            "rotatebox" => {
                let deg = self
                    .arg_text(args.get(args.len().saturating_sub(2)))
                    .unwrap_or_default();
                let body = self.conv_arg(args.last());
                out.push(Node::Box {
                    kind: BoxKind::Rotate(LengthExpr(deg)),
                    body,
                });
            }
            "resizebox" => {
                // \resizebox{w}{h}{..}: `!` keeps the aspect ratio (SPEC §5.8)
                let star = matches!(a(0).map(|x| &x.value), Some(ArgValue::Bool(true)));
                let w = self
                    .arg_src(args.get(args.len().saturating_sub(3)))
                    .unwrap_or_default();
                let h = self
                    .arg_src(args.get(args.len().saturating_sub(2)))
                    .unwrap_or_default();
                let len = |s: &str| (s.trim() != "!").then(|| LengthExpr(s.to_string()));
                let spec = crate::tree::AdjustSpec {
                    width: len(&w),
                    height: len(&h),
                    total: star,
                    ..Default::default()
                };
                let body = self.conv_arg(args.last());
                out.push(Node::Box {
                    kind: BoxKind::Adjust(Box::new(spec)),
                    body,
                });
            }
            "centerline" | "leftline" | "rightline" => {
                // \par\hbox to\hsize{..}: a box in vertical mode (SPEC §5.7)
                let pos = match name.as_str() {
                    "centerline" => 'c',
                    "leftline" => 'l',
                    _ => 'r',
                };
                let body = self.conv_arg(a(0));
                out.push(Node::ParBreak);
                out.push(Node::Box {
                    kind: BoxKind::Line(pos),
                    body,
                });
            }
            "hrule" if !args.is_empty() => {
                // `\hrule height h` as the expander reads it (SPEC §4.5)
                let h = self.arg_src(a(0)).unwrap_or_else(|| "0.4pt".into());
                out.push(Node::Rule {
                    raise: None,
                    width: LengthExpr(String::new()),
                    height: LengthExpr(h),
                });
            }
            "rule" => {
                let raise = self.arg_src(a(0)).filter(|s| !s.is_empty()).map(LengthExpr);
                let w = self.arg_src(a(1)).unwrap_or_default();
                let h = self.arg_src(a(2)).unwrap_or_default();
                out.push(Node::Rule {
                    raise,
                    width: LengthExpr(w),
                    height: LengthExpr(h),
                });
            }
            "verb" | "lstinline" | "mintinline" => {
                let t = args
                    .iter()
                    .rev()
                    .find_map(|x| match &x.value {
                        ArgValue::Verbatim(s) => Some(self.s(*s).to_string()),
                        _ => None,
                    })
                    .unwrap_or_default();
                out.push(Node::Verbatim {
                    text: t,
                    listing: false,
                    inline: true,
                });
            }
            "item" => {
                // \item outside a list: render its label
                let body = self.conv_arg(a(0));
                out.extend(body);
            }
            "printindex" => out.push(Node::Index),
            "index" => {
                // imakeidx/memoir `\index[name]{entry}`: one index
                let raw = self.arg_src(c.args.last()).unwrap_or_default();
                let anchor = self.new_anchor();
                out.push(Node::Anchor(anchor.clone()));
                let e = self.index_entry(&raw, anchor);
                self.index.push(e);
            }
            "makeindex"
            | "glossary"
            | "makeglossary"
            | "nofiles"
            | "bibliographystyle"
            | "addbibresource"
            | "pdfbookmark"
            | "phantomsection"
            | "sisetup"
            | "usetikzlibrary"
            | "pgfplotsset"
            | "setcounter"
            | "protect"
            | "relax"
            // `\bgroup`/`\egroup` outside a macro's box: no grouping effect (§3.3)
            | "bgroup"
            | "egroup"
            | "leavevmode"
            | "ignorespaces"
            | "unskip"
            | "null"
            | "strut"
            | "hyphenation"
            | "typeout"
            | "message"
            | "makeatletter"
            | "makeatother"
            | "onehalfspacing"
            | "singlespacing"
            | "doublespacing"
            | "captionsetup"
            | "DeclareOption"
            | "ProcessOptions"
            | "ExecuteOptions"
            | "AtBeginDocument"
            | "AtEndDocument"
            | "theoremstyle*"
            | "arraybackslash"
            | "tracingall"
            | "microtypesetup"
            | "PassOptionsToPackage"
            | "samepage"
            | "showthe"
            | "badness"
            | "usetheme"
            | "usecolortheme"
            | "pdfinfo"
            | "noindentafter"
            | "selectfont"
            | "fontencoding"
            | "fontfamily"
            | "fontseries"
            | "fontshape"
            | "linespread"
            | "urlstyle"
            | "frenchbsetup"
            | "babelprovide"
            | "thinmuskip"
            | "ExplSyntaxOn"
            | "ExplSyntaxOff"
            | "endinput"
            | "nopagebreak"
            | "clubpenalty"
            | "widowpenalty" => {}
            "bibliography" | "printbibliography" => {
                out.push(Node::Bibliography(Vec::new()));
            }
            "ding" | "Pisymbol" => {
                // pifont (SPEC §5.3): \ding{n} = \Pisymbol{pzd}{n}
                let (fam, num) = if name == "ding" {
                    (Some("pzd".to_string()), self.arg_text(a(0)))
                } else {
                    (self.arg_text(a(0)), self.arg_text(a(1)))
                };
                let n = num.and_then(|s| s.trim().parse::<u8>().ok());
                if let (Some("pzd"), Some(n)) = (fam.as_deref().map(str::trim), n) {
                    self.push_text(out, &crate::encoding::ding(n).to_string());
                }
            }
            "textsuperscript" => {
                let body = self.conv_arg(a(0));
                out.push(Node::Box {
                    kind: BoxKind::Sup,
                    body,
                });
            }
            "textls" => {
                // microtype letterspacing: \textls[amount]{text}, amount in 1/1000 em
                let amount = self
                    .arg_text(args.iter().find(|x| matches!(x.shape, ArgShape::Bracket)))
                    .and_then(|s| s.parse::<i32>().ok())
                    .unwrap_or(100);
                let body = self.conv_arg(args.last());
                let mut v = Vec::new();
                for n in body {
                    match n {
                        Node::Text(t) => {
                            for (i, ch) in t.chars().enumerate() {
                                if i > 0 {
                                    v.push(Node::Kern(LengthExpr(format!(
                                        "{}em",
                                        f64::from(amount) / 1000.0
                                    ))));
                                }
                                v.push(Node::Text(ch.to_string()));
                            }
                        }
                        other => v.push(other),
                    }
                }
                out.push(Node::Group(v));
            }
            "underline" | "emph*" | "uline" | "textnormal*" | "NoCaseChange" => {
                let body = self.conv_arg(args.last());
                out.push(Node::Group(body));
            }
            "SI" | "qty" | "num" | "si" | "unit" | "ang" | "numlist" | "qtyrange" | "numrange"
            | "complexnum" | "SIrange" => {
                let inner = packages::siunitx(self, &name, c);
                out.push(Node::Group(inner));
            }
            "multirow" => {
                let rows = self
                    .arg_text(a(1))
                    .and_then(|t| t.trim().parse::<i32>().ok())
                    .unwrap_or(1);
                let w = self.arg_src(a(3)).unwrap_or_default();
                let width = (!matches!(w.trim(), "*" | "=" | "")).then_some(LengthExpr(w));
                let body = self.conv_arg(args.last());
                out.push(Node::Box {
                    kind: BoxKind::MultiRow { rows, width },
                    body,
                });
            }
            "multicolumn" => {
                let body = self.conv_arg(args.last());
                out.push(Node::Group(body));
            }
            "hline" | "toprule" | "midrule" | "bottomrule" | "cline" | "cmidrule"
            | "addlinespace" | "endhead" | "endfirsthead" | "endfoot" | "endlastfoot"
            | "noalign" | "specialrule" | "morecmidrules" => {}
            "columnbreak" => out.push(Node::ColumnBreak),
            "newblock" | "marginpar" => {
                if name == "marginpar" {
                    self.warn_once(
                        "marginpar",
                        span,
                        "`\\marginpar` is not supported yet; the note is dropped".into(),
                    );
                }
            }
            "pagebreak*" => out.push(Node::NewPage),
            "thepage" => out.push(Node::PageVar(PageVar::Page)),
            "leftmark" => out.push(Node::PageVar(PageVar::LeftMark)),
            "rightmark" => out.push(Node::PageVar(PageVar::RightMark)),
            "quad" | "qquad" | "enskip" => out.push(Node::HSpace {
                len: LengthExpr(match name.as_str() {
                    "quad" => "1em".into(),
                    "qquad" => "2em".into(),
                    _ => "0.5em".into(),
                }),
                star: false,
            }),
            "tikz" => {}
            _ => {
                if let Some(d) = self.theorems.get(&name) {
                    let _ = d;
                }
                if !c.known {
                    // §3.3: render the last mandatory argument
                    if let Some(last) = args
                        .iter()
                        .rev()
                        .find(|x| matches!(x.shape, ArgShape::Brace))
                    {
                        let body = self.conv_arg(Some(last));
                        out.push(Node::Group(body));
                    }
                } else if let Some(last) = args
                    .iter()
                    .rev()
                    .find(|x| matches!(x.shape, ArgShape::Brace) && x.span.is_some())
                {
                    // a known command without native semantics: keep its text
                    if !is_silent_command(&name) {
                        let body = self.conv_arg(Some(last));
                        out.push(Node::Group(body));
                    }
                }
            }
        }
    }

    fn fancy(&mut self, name: &str, c: &Command) {
        let args = &c.args;
        let (sel, content) = match name {
            "fancyhf" => {
                self.settings.fancy.head.clear();
                self.settings.fancy.foot.clear();
                return;
            }
            "lhead" | "chead" | "rhead" | "lfoot" | "cfoot" | "rfoot" => {
                let s = name[..1].to_uppercase();
                (s, self.conv_arg(args.last()))
            }
            _ => {
                let sel = self.arg_text(args.first()).unwrap_or_default();
                (
                    if sel.is_empty() { "LRC".into() } else { sel },
                    self.conv_arg(args.last()),
                )
            }
        };
        let foot = name.ends_with("foot");
        let target = if foot {
            &mut self.settings.fancy.foot
        } else {
            &mut self.settings.fancy.head
        };
        for s in sel.split(',') {
            target.push((s.trim().to_uppercase(), content.clone()));
        }
    }

    fn document_class(&mut self, c: &Command, span: Span) {
        let opts = self.arg_text(c.args.first()).unwrap_or_default();
        let name = self.arg_text(c.args.get(1)).unwrap_or_default();
        let options: Vec<String> = opts
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let module = crate::classes::lookup(&name, &options);
        let family = crate::bookclasses::lookup(&name, &options);
        let base = match name.as_str() {
            "report" | "book" => name.clone(),
            "amsart" | "article" => name.clone(),
            "beamer" => name.clone(),
            _ if module.is_some() => name.clone(),
            _ if family.is_some() => family.as_ref().map_or("book", |f| f.base).to_string(),
            other => {
                self.sink.emit(Diagnostic::new(
                    codes::DOC_UNKNOWN_CLASS,
                    format!("unknown document class `{other}`; using `article`"),
                ));
                "article".into()
            }
        };
        self.class.name.clone_from(&base);
        if self.class.has_chapters() {
            self.counters = Counters::report();
            self.class.titlepage = true;
        }
        if base == "book" {
            self.class.twoside = true;
            self.class.openright = true;
        }
        if let Some(f) = &family {
            // memoir, KOMA-Script, amsbook: their defaults, then the options below
            self.class.family = f.family;
            self.class.size = f.size;
            self.class.paper = f.paper.to_string();
            self.class.twoside = f.twoside;
            self.class.openright = f.openright;
        }
        for o in &options {
            match o.as_str() {
                "10pt" => self.class.size = 10,
                "11pt" => self.class.size = 11,
                "12pt" => self.class.size = 12,
                "twoside" => self.class.twoside = true,
                "oneside" => self.class.twoside = false,
                "twocolumn" => self.class.twocolumn = true,
                "titlepage" => self.class.titlepage = true,
                "notitlepage" => self.class.titlepage = false,
                "openany" => self.class.openright = false,
                "openright" => self.class.openright = true,
                p if p.ends_with("paper") => self.class.paper = p.to_string(),
                _ => {}
            }
        }
        self.class.options = options;
        if self.class.name == "book" {
            self.settings.page_style = "headings".into();
        }
        if let Some(f) = &family {
            self.settings.page_style = f.page_style.to_string();
            if let Some(t) = crate::bookclasses::size_table(&f.family, self.class.size) {
                for (i, (sz, sk)) in t.iter().enumerate() {
                    let a = crate::class::pt(sz).0;
                    let b = crate::class::pt(sk).0;
                    self.settings.size_overrides.insert(i, (a, b));
                }
            }
            for (lvl, st) in crate::bookclasses::section_styles(&f.family) {
                self.settings.section_styles.insert(lvl, st);
            }
            if matches!(f.family, ClassFamily::Koma(_)) {
                // KOMA-Script: `\parindent` 1em
                self.settings
                    .lengths
                    .push(("parindent".into(), LengthExpr("1em".into()), false));
            } else if f.family == ClassFamily::Ams {
                self.settings
                    .lengths
                    .push(("parindent".into(), LengthExpr("18pt".into()), false));
            }
        }
        if let Some(m) = module {
            self.apply_class_module(m, span);
        }
        if self.class.name == "beamer" {
            let opts = self.class.options.clone();
            self.beamer_class(&opts, false);
            for p in [
                "hyperref", "xcolor", "graphicx", "amsmath", "amssymb", "amsthm", "geometry",
            ] {
                self.load_package(p, Vec::new(), span);
            }
        }
    }

    /// fancyhdr's `\f@nch@initialise`, run when the package is loaded (SPEC §5.8):
    /// `\fancyhead[l]{\slshape\rightmark}`, `\fancyhead[r]{\slshape\leftmark}`
    /// (`[el,or]` and `[er,ol]` with `twoside`) and `\fancyfoot[c]{\rmfamily\thepage}`.
    fn fancyhdr_defaults(&mut self) {
        let sl = |v: PageVar| {
            vec![Node::Group(vec![
                Node::Font(FontDecl::Shape(crate::tree::Shape::Slanted)),
                Node::PageVar(v),
            ])]
        };
        let (right_sel, left_sel): (&[&str], &[&str]) = if self.class.twoside {
            (&["EL", "OR"], &["ER", "OL"])
        } else {
            (&["L"], &["R"])
        };
        let f = &mut self.settings.fancy;
        f.head.clear();
        f.foot.clear();
        for s in right_sel {
            f.head.push(((*s).into(), sl(PageVar::RightMark)));
        }
        for s in left_sel {
            f.head.push(((*s).into(), sl(PageVar::LeftMark)));
        }
        f.foot.push((
            "C".into(),
            vec![Node::Group(vec![
                Node::Font(FontDecl::Family(crate::tree::Family::Roman)),
                Node::PageVar(PageVar::Page),
            ])],
        ));
    }

    /// ICML's running title: `\fancyhead[C]{\small\bf title}`.
    fn icml_running_title(&mut self, t: Vec<Node>) {
        self.settings.fancy.head.retain(|(k, _)| k != "C");
        let mut g = vec![
            Node::Font(FontDecl::Size(Size::Small)),
            Node::Font(FontDecl::Series(Series::Bold)),
        ];
        g.extend(t);
        self.settings
            .fancy
            .head
            .push(("C".into(), vec![Node::Group(g)]));
        if !self.settings.fancy.foot.iter().any(|(k, _)| k == "C") {
            self.settings
                .fancy
                .foot
                .push(("C".into(), vec![Node::PageVar(PageVar::Page)]));
        }
    }

    /// A native class module (SPEC §5.7, `classes.rs`): its data goes into the
    /// channels a class-author `.cls` would use, before the class options the
    /// document gives; its packages are loaded as `\RequirePackage`s.
    fn apply_class_module(&mut self, m: crate::classes::ClassModule, span: Span) {
        let explicit_size = self
            .class
            .options
            .iter()
            .any(|o| matches!(o.as_str(), "10pt" | "11pt" | "12pt"));
        if !explicit_size || self.class.name == "elsarticle" {
            self.class.size = m.size;
        }
        self.class.twocolumn = m.twocolumn;
        self.class.paper = m.paper.to_string();
        for (i, (sz, sk)) in m.sizes.iter().enumerate() {
            let a = crate::class::pt(sz).0;
            let b = crate::class::pt(sk).0;
            self.settings.size_overrides.insert(i, (a, b));
        }
        for (k, v) in m.lengths {
            self.settings
                .lengths
                .push((k.to_string(), LengthExpr(v), false));
        }
        for (k, v) in m.names {
            self.settings.names.insert(k.to_string(), v.to_string());
        }
        for (lvl, st) in m.sections {
            self.settings.section_styles.insert(lvl, st);
        }
        for (ctr, fmt) in m.formats {
            self.counters.set_format(ctr, fmt);
        }
        if let Some(e) = m.encoding {
            self.settings.encoding = e.to_string();
        }
        self.settings.page_style = m.page_style.to_string();
        self.settings.class_style = m.style;
        for p in m.packages {
            let (name, opts) = match p.split_once('[') {
                Some((n, o)) => (
                    n,
                    o.trim_end_matches(']')
                        .split(',')
                        .map(str::to_string)
                        .collect(),
                ),
                None => (*p, Vec::new()),
            };
            self.load_package(name, opts, span);
        }
        if m.page_style == "fancy" {
            // the style's own `\fancyhf{} \fancyfoot[C]{\thepage}` (icml20xx.sty)
            self.settings.fancy.head.clear();
            self.settings.fancy.foot.clear();
            self.settings
                .fancy
                .foot
                .push(("C".into(), vec![Node::PageVar(PageVar::Page)]));
        }
        for (k, key, v) in m.caption {
            self.settings
                .caption
                .push(((*k).to_string(), (*key).to_string(), (*v).to_string()));
        }
    }

    fn load_package(&mut self, name: &str, opts: Vec<String>, span: Span) {
        let first_fancyhdr = name == "fancyhdr" && !self.settings.packages.contains_key(name);
        // packages without a module were already reported by the parser (W0003)
        let _ = (self.registry.load(name, &opts, &mut self.settings), span);
        if first_fancyhdr {
            self.fancyhdr_defaults();
        }
        if !self.settings.packages.contains_key(name) {
            if let Some(m) = crate::classes::lookup_package(name, &opts) {
                // a style that sets the page like a class (ICML, SPEC §5.7)
                self.settings
                    .packages
                    .insert(name.to_string(), opts.clone());
                self.apply_class_module(m, span);
                let show = opts.iter().any(|o| o == "accepted" || o == "preprint");
                if !show {
                    self.settings.ruler = Some(crate::classes::Ruler::Icml);
                }
                let notice = if opts.iter().any(|o| o == "accepted") {
                    "Proceedings of the 43rd International Conference on Machine Learning, \
                     Seoul, South Korea. PMLR 306, 2026. Copyright 2026 by the author(s)."
                        .to_string()
                } else if opts.iter().any(|o| o == "preprint") {
                    format!("Preprint. {}.", today(&self.language, self.settings.today))
                } else {
                    "Preliminary work. Under review by the International Conference on \
                     Machine Learning (ICML). Do not distribute."
                        .to_string()
                };
                self.settings.names.insert("@icmlnotice".into(), notice);
                // its \hypersetup: colorlinks in mydarkblue, no borders
                self.settings
                    .colors
                    .define_model("mydarkblue", "rgb", "0,0.08,0.45");
                for (k, v) in [
                    ("colorlinks", "true"),
                    ("linkcolor", "mydarkblue"),
                    ("citecolor", "mydarkblue"),
                    ("urlcolor", "mydarkblue"),
                    ("filecolor", "mydarkblue"),
                ] {
                    self.settings.pdf_info.insert(k.into(), v.into());
                }
                if show {
                    self.settings.names.insert("@icmlshow".into(), "1".into());
                }
            }
        }
        if name == "beamerarticle" && self.beamer.is_none() {
            // beamer's article mode (SPEC §5.10.6)
            self.beamer_class(&opts, true);
        }
        if name == "babel" {
            // the last language option is the main language
            if let Some(l) = opts.iter().rev().find(|o| !o.contains('=')) {
                self.settings.language.clone_from(l);
                self.language.clone_from(l);
            }
        }
        if name == "fontenc" {
            if let Some(e) = opts.last() {
                self.settings.encoding.clone_from(e);
            }
        }
        if name == "geometry" {
            for o in &opts {
                let (k, v) = o.split_once('=').unwrap_or((o, ""));
                self.settings.geometry.push((k.to_string(), v.to_string()));
            }
        }
        if name == "hyperref" {
            for o in &opts {
                let (k, v) = o.split_once('=').unwrap_or((o, ""));
                self.settings
                    .pdf_info
                    .insert(k.to_string(), keyval::strip_braces(v).to_string());
            }
        }
        self.color_package(name, &opts);
        // a package loaded again keeps its options and adds new ones (LaTeX loads it
        // once; later options are checked against the first load)
        let e = self.settings.packages.entry(name.to_string()).or_default();
        for o in opts {
            if !e.contains(&o) {
                e.push(o);
            }
        }
    }

    fn heading(&mut self, name: &str, c: &Command, out: &mut Vec<Node>) {
        let star = matches!(c.args.first().map(|x| &x.value), Some(ArgValue::Bool(true)));
        let short = match c.args.get(1).map(|x| &x.value) {
            Some(ArgValue::Nodes(_)) => Some(self.conv_arg(c.args.get(1))),
            _ => None,
        };
        let title = self.conv_arg(c.args.get(2));
        self.heading_of(name, star, !star, short, title, out);
    }

    /// A sectioning command at level `name`: numbered unless `star`, in the contents if
    /// `toc` (KOMA-Script's `\addchap` is unnumbered with an entry).
    pub(super) fn heading_of(
        &mut self,
        name: &str,
        star: bool,
        toc: bool,
        short: Option<Vec<Node>>,
        title: Vec<Node>,
        out: &mut Vec<Node>,
    ) {
        let level = match name {
            "part" => -1,
            "chapter" => 0,
            "section" => 1,
            "subsection" => 2,
            "subsubsection" => 3,
            "paragraph" => 4,
            _ => 5,
        };
        let plain = crate::tree::plain_text(&title);
        let numbered = !star
            && i64::from(level) <= self.counters.get("secnumdepth")
            && (level != 0 || self.mainmatter || self.appendix)
            && (level != -1 || self.mainmatter);
        let anchor;
        let number = if numbered {
            anchor = self.refstep(name, plain.clone());
            Some(self.counters.the(name))
        } else {
            anchor = self.new_anchor();
            if let Some(cur) = &mut self.cur {
                // \label after a starred heading still binds to the last counter, but
                // \nameref sees the new title
                cur.name.clone_from(&plain);
            }
            None
        };
        if toc {
            let toc_title = short.clone().unwrap_or_else(|| title.clone());
            if !self.toc_off && (i64::from(level) <= self.counters.get("tocdepth") || level <= 0) {
                self.toc.push(TocEntry {
                    list: ListOf::Contents,
                    level,
                    number: number.clone().unwrap_or_default(),
                    plain: crate::tree::plain_text(&toc_title),
                    title: toc_title,
                    anchor: anchor.clone(),
                });
            }
        }
        let mark = short
            .as_ref()
            .map_or_else(|| plain.clone(), |s| crate::tree::plain_text(s));
        out.push(Node::Heading {
            level,
            number,
            title,
            mark,
            anchor,
            appendix: self.appendix,
        });
    }

    fn caption(&mut self, c: &Command, out: &mut Vec<Node>) {
        let star = matches!(c.args.first().map(|x| &x.value), Some(ArgValue::Bool(true)));
        let (short_i, long_i) = if matches!(c.args.first().map(|x| x.shape), Some(ArgShape::Star)) {
            (1, 2)
        } else {
            (0, 1)
        };
        let kind = self.in_float.unwrap_or(FloatKind::Figure);
        if self.sub_counter > 0 && self.boxes.in_sub > 0 {
            // a subcaption inside a subfigure
            let sub = crate::counters::NumStyle::Alph.format(i64::from(self.sub_counter));
            let parent = self.parent_float_counter(kind);
            // subcaption: the float's number is the one its own \caption will take
            let num = if self.boxes.main_caption {
                self.counters.the(parent)
            } else {
                let mut c = self.counters.clone();
                c.step(parent);
                c.the(parent)
            };
            let value = format!("{num}{sub}");
            let anchor = self.new_anchor();
            self.cur = Some(CurLabel {
                value,
                counter: format!("sub{parent}"),
                name: String::new(),
                anchor: anchor.clone(),
            });
            let text = self.conv_arg(c.args.get(long_i));
            out.push(Node::Anchor(anchor));
            out.push(Node::Caption(Caption {
                label: format!("({sub})"),
                text,
                sub: true,
                kind,
            }));
            self.float_has_caption = true;
            self.flush_pending_labels();
            return;
        }
        let (counter, name) = match kind {
            FloatKind::Figure => ("figure", self.name("figurename")),
            FloatKind::Table => ("table", self.name("tablename")),
            FloatKind::Listing => ("lstlisting", self.name("lstlistingname")),
        };
        let text = self.conv_arg(c.args.get(long_i));
        let short = match c.args.get(short_i).map(|x| &x.value) {
            Some(ArgValue::Nodes(_)) => Some(self.conv_arg(c.args.get(short_i))),
            _ => None,
        };
        if star {
            out.push(Node::Caption(Caption {
                label: String::new(),
                text,
                sub: false,
                kind,
            }));
            return;
        }
        let anchor = self.refstep(counter, crate::tree::plain_text(&text));
        self.boxes.main_caption = true;
        let number = self.counters.the(counter);
        // \@caption begins with \par: the anchor goes after the paragraph before it, which
        // loses its trailing space (TeX §1096)
        out.push(Node::ParBreak);
        out.push(Node::Anchor(anchor.clone()));
        let toc_title = short.unwrap_or_else(|| text.clone());
        if kind != FloatKind::Listing && !self.toc_off {
            self.toc.push(TocEntry {
                list: if kind == FloatKind::Figure {
                    ListOf::Figures
                } else {
                    ListOf::Tables
                },
                level: 1,
                number: number.clone(),
                plain: crate::tree::plain_text(&toc_title),
                title: toc_title,
                anchor,
            });
        }
        out.push(Node::Caption(Caption {
            label: format!("{name} {number}"),
            text,
            sub: false,
            kind,
        }));
        self.float_has_caption = true;
        self.flush_pending_labels();
    }

    fn parent_float_counter(&self, k: FloatKind) -> &'static str {
        match k {
            FloatKind::Table => "table",
            _ => "figure",
        }
    }

    fn flush_pending_labels(&mut self) {
        for (key, span) in std::mem::take(&mut self.float_pending_labels) {
            // D-004: a label before the caption binds to the float, with a warning
            self.sink.emit(
                Diagnostic::new(
                    codes::DOC_LABEL_BEFORE_CAPTION,
                    format!("`\\label{{{key}}}` comes before `\\caption`; it refers to the float"),
                )
                .with_primary(span, "label here")
                .with_note("LaTeX would bind it to the enclosing section (D-004)"),
            );
            self.bind_label(&key);
        }
    }

    /// Parses makeindex syntax: `sort@display!sub|encap` (`"` quotes the next char).
    fn index_entry(&mut self, raw: &str, anchor: String) -> crate::tree::IndexEntry {
        let mut levels_raw: Vec<String> = vec![String::new()];
        let mut encap: Option<String> = None;
        let mut depth = 0i32;
        let mut chars = raw.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '"' => {
                    if let Some(n) = chars.next() {
                        if let Some(l) = levels_raw.last_mut() {
                            l.push(n);
                        }
                    }
                }
                '{' => {
                    depth += 1;
                    if let Some(l) = levels_raw.last_mut() {
                        l.push(c);
                    }
                }
                '}' => {
                    depth -= 1;
                    if let Some(l) = levels_raw.last_mut() {
                        l.push(c);
                    }
                }
                '!' if depth == 0 => levels_raw.push(String::new()),
                '|' if depth == 0 => {
                    encap = Some(chars.by_ref().collect());
                }
                _ => {
                    if let Some(l) = levels_raw.last_mut() {
                        l.push(c);
                    }
                }
            }
        }
        let mut levels = Vec::new();
        for l in levels_raw {
            let (sort, disp) = match l.split_once('@') {
                Some((s, d)) => (s.trim().to_string(), d.trim().to_string()),
                None => (l.trim().to_string(), l.trim().to_string()),
            };
            let nodes = self.label_nodes(&disp);
            levels.push((sort, nodes));
        }
        let (encap, see) = match encap {
            Some(e) => {
                if let Some(rest) = e.strip_prefix("seealso") {
                    (
                        Some("seealso".to_string()),
                        Some(keyval::strip_braces(rest).to_string()),
                    )
                } else if let Some(rest) = e.strip_prefix("see") {
                    (
                        Some("see".to_string()),
                        Some(keyval::strip_braces(rest).to_string()),
                    )
                } else {
                    (Some(e), None)
                }
            }
            None => (None, None),
        };
        crate::tree::IndexEntry {
            levels,
            encap,
            see,
            anchor,
        }
    }

    fn name(&self, n: &str) -> String {
        self.settings
            .names
            .get(n)
            .cloned()
            .unwrap_or_else(|| default_name(n, &self.class.name).to_string())
    }

    // ------------------------------------------------------------ environments

    #[allow(clippy::too_many_lines)]
    fn environment(&mut self, id: NodeId, e: &Environment, out: &mut Vec<Node>) {
        let name = self.s(e.name).to_string();
        let span = self.ast.span(id);
        let base = name.trim_end_matches('*');
        if self.beamer_environment(&name, e, out) {
            return;
        }
        match base {
            "itemize" | "enumerate" | "description" => {
                let kind = match base {
                    "itemize" => ListKind::Itemize,
                    "enumerate" => ListKind::Enumerate,
                    _ => ListKind::Description,
                };
                let inline = name.ends_with('*');
                self.list_env(&name, kind, inline, e, out);
                return;
            }
            _ => {}
        }
        if let Some(&(kind, _)) = self.new_lists.get(&name) {
            self.list_env(&name, kind, false, e, out);
            return;
        }
        if let Some(def) = self.theorems.get(&name).cloned() {
            self.theorem_env(&def, e, out);
            return;
        }
        if self.boxes_environment(id, &name, e, out) || self.bookclass_environment(&name, e, out) {
            return;
        }
        match name.as_str() {
            "document" => self.list(&e.body, out),
            "quote" | "quotation" | "verse" | "center" | "flushleft" | "flushright" => {
                let kind = match name.as_str() {
                    "quote" => EnvKind::Quote,
                    "quotation" => EnvKind::Quotation,
                    "verse" => EnvKind::Verse,
                    "center" => EnvKind::Center,
                    "flushleft" => EnvKind::FlushLeft,
                    _ => EnvKind::FlushRight,
                };
                let mut body = Vec::new();
                self.list(&e.body, &mut body);
                out.push(Node::Env { kind, body });
            }
            "figure" | "figure*" | "table" | "table*" => {
                let kind = if name.starts_with("figure") {
                    FloatKind::Figure
                } else {
                    FloatKind::Table
                };
                let placement = self.arg_text(e.args.first()).unwrap_or_default();
                let saved = (
                    self.in_float.replace(kind),
                    std::mem::take(&mut self.float_pending_labels),
                    std::mem::replace(&mut self.float_has_caption, false),
                );
                // subfigure letters restart in every float (SPEC §5.4)
                let saved_sub = std::mem::replace(&mut self.sub_counter, 0);
                let saved_mc = std::mem::replace(&mut self.boxes.main_caption, false);
                let mut body = Vec::new();
                self.list(&e.body, &mut body);
                self.sub_counter = saved_sub;
                self.boxes.main_caption = saved_mc;
                for (key, _) in std::mem::take(&mut self.float_pending_labels) {
                    self.bind_label(&key);
                }
                self.in_float = saved.0;
                self.float_pending_labels = saved.1;
                self.float_has_caption = saved.2;
                out.push(Node::Float {
                    kind,
                    placement,
                    body,
                    wide: name.ends_with('*'),
                });
            }
            "subfigure" | "subtable" => {
                let pos = self
                    .arg_text(e.args.first())
                    .and_then(|s| s.chars().next())
                    .unwrap_or('c');
                let w = self
                    .arg_src(e.args.get(2).or(e.args.last()))
                    .unwrap_or_default();
                self.sub_counter += 1;
                let saved_sub = self.sub_counter;
                self.boxes.in_sub += 1;
                let mut body = Vec::new();
                self.list(&e.body, &mut body);
                self.boxes.in_sub -= 1;
                self.sub_counter = saved_sub;
                out.push(Node::Box {
                    kind: BoxKind::Par {
                        width: LengthExpr(w),
                        pos,
                        minipage: true,
                    },
                    body,
                });
                // the next subfigure gets the next letter; reset when the float ends
                if self.in_float.is_none() {
                    self.sub_counter = 0;
                }
            }
            "minipage" => {
                let pos = self
                    .arg_text(e.args.first())
                    .and_then(|s| s.chars().next())
                    .unwrap_or('c');
                let w = self.arg_src(e.args.last()).unwrap_or_default();
                self.in_minipage += 1;
                let saved_mp = self.counters.get("mpfootnote");
                self.counters.set("mpfootnote", 0);
                let mut body = Vec::new();
                self.list(&e.body, &mut body);
                self.counters.set("mpfootnote", saved_mp);
                self.in_minipage -= 1;
                out.push(Node::Box {
                    kind: BoxKind::Par {
                        width: LengthExpr(w),
                        pos,
                        minipage: true,
                    },
                    body,
                });
            }
            "abstract" => {
                let mut body = Vec::new();
                self.list(&e.body, &mut body);
                if self.settings.class_style.abstract_kind == crate::classes::AbstractKind::InTitle
                {
                    // acmart, elsarticle, revtex: part of the title block (SPEC §5.7)
                    self.title.abstract_body = Some(body);
                } else {
                    out.push(Node::Abstract(body));
                }
            }
            "icmlauthorlist" => {
                // \setlength\topsep{0pt}\setlength\parskip{0pt}\begin{center}
                let mut body = vec![
                    Node::Par(ParDecl::Centering),
                    Node::SetLength {
                        name: "parskip".into(),
                        value: LengthExpr("0pt".into()),
                        add: false,
                    },
                ];
                self.list(&e.body, &mut body);
                body.push(Node::ParBreak);
                out.push(Node::ParBreak);
                out.push(Node::Group(body));
            }
            "algorithmic" => {
                // algorithmic: one line per statement
                let mut body = Vec::new();
                self.list(&e.body, &mut body);
                out.push(Node::ParBreak);
                out.push(Node::Group(body));
                out.push(Node::ParBreak);
            }
            "frontmatter" => {
                // elsarticle: the title block is set at the end of the front matter
                let mut body = Vec::new();
                self.list(&e.body, &mut body);
                out.extend(body);
                out.push(Node::TitleBlock(Box::new(self.title.clone())));
            }
            "IEEEkeywords" | "keyword" => {
                let mut body = Vec::new();
                self.list(&e.body, &mut body);
                if self.settings.class_style.abstract_kind == crate::classes::AbstractKind::InTitle
                {
                    self.title.keywords = Some(body);
                } else {
                    // IEEEtran: \small\bfseries\textit{Index Terms}---
                    let mut k = vec![
                        Node::Font(FontDecl::Size(Size::Small)),
                        Node::Font(FontDecl::Series(Series::Bold)),
                        Node::Group(vec![
                            Node::Font(FontDecl::Shape(Shape::Italic)),
                            Node::Text("Index Terms".into()),
                        ]),
                        Node::Text("\u{2014}".into()),
                    ];
                    k.extend(body);
                    out.push(Node::Group(k));
                    out.push(Node::ParBreak);
                }
            }
            "CCSXML" => {}
            "titlepage" => {
                let mut body = Vec::new();
                self.list(&e.body, &mut body);
                out.push(Node::ClearPage { double: false });
                out.push(Node::PageStyle {
                    style: "empty".into(),
                    this_page: true,
                });
                out.extend(body);
                out.push(Node::ClearPage { double: false });
            }
            "proof" => {
                let note = match e.args.first().map(|x| &x.value) {
                    Some(ArgValue::Nodes(_)) => Some(self.conv_arg(e.args.first())),
                    _ => None,
                };
                let mut body = Vec::new();
                self.list(&e.body, &mut body);
                let head = note
                    .as_ref()
                    .map_or_else(|| self.name("proofname"), |n| crate::tree::plain_text(n));
                out.push(Node::Theorem(Box::new(Theorem {
                    head,
                    note: None,
                    style: "proof".into(),
                    body,
                })));
            }
            "verbatim" | "Verbatim" | "lstlisting" | "minted" | "alltt" => {
                let text = e
                    .body
                    .iter()
                    .find_map(|&b| match self.ast.kind(b) {
                        NodeKind::VerbatimText(t) => Some(self.s(*t).to_string()),
                        _ => None,
                    })
                    .unwrap_or_default();
                if name == "lstlisting" {
                    let opts = self.arg_src(e.args.first()).unwrap_or_default();
                    self.lstlisting_env(&opts, &text, out);
                    return;
                }
                out.push(Node::Verbatim {
                    text,
                    listing: false,
                    inline: false,
                });
            }
            "comment" => {}
            "tabular" | "tabular*" | "tabularx" | "longtable" | "array" | "tabulary" => {
                if let Some(t) = self.tabular(&name, e) {
                    out.push(Node::Tabular(Box::new(t)));
                }
            }
            "equation" | "equation*" | "align" | "align*" | "gather" | "gather*" | "multline"
            | "multline*" | "flalign" | "flalign*" | "alignat" | "alignat*" | "eqnarray"
            | "eqnarray*" | "displaymath" | "math" => {
                if name == "math" {
                    out.push(Node::Math {
                        body: e.body.clone(),
                        display: false,
                    });
                    return;
                }
                let m = self.math_env(&name, e);
                out.push(Node::DisplayMath(m));
            }
            "subequations" => {
                self.counters.step("equation");
                let parent = self.counters.the("equation");
                let anchor = self.new_anchor();
                self.cur = Some(CurLabel {
                    value: parent.clone(),
                    counter: "equation".into(),
                    name: String::new(),
                    anchor: anchor.clone(),
                });
                out.push(Node::Anchor(anchor));
                let saved = self.subequation.replace((parent, 0));
                self.list(&e.body, out);
                self.subequation = saved;
            }
            "otherlanguage" | "otherlanguage*" => {
                let l = self.arg_text(e.args.first()).unwrap_or_default();
                let saved = std::mem::replace(&mut self.language, l.clone());
                let mut body = vec![Node::Language(l)];
                self.list(&e.body, &mut body);
                self.language = saved.clone();
                body.push(Node::Language(saved));
                out.push(Node::Group(body));
            }
            "multicols" | "multicols*" => {
                let n = self
                    .arg_text(e.args.first())
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(2);
                let pre = self.conv_arg(e.args.get(1));
                let mut body = Vec::new();
                self.list(&e.body, &mut body);
                out.push(Node::MultiCols {
                    n,
                    pre,
                    body,
                    star: name.ends_with('*'),
                });
            }
            "thebibliography" => self.thebibliography(e, out),
            "tikzpicture" | "axis" | "pgfpicture" | "picture" => {
                self.warn_once(
                    "tikz",
                    span,
                    format!("`{name}` is not supported yet (SPEC §9.1 phase 3); it is left out"),
                );
            }
            "frame" | "block" | "columns" | "column" | "alertblock" | "exampleblock" => {
                self.list(&e.body, out);
            }
            _ => {
                // unknown environment: body in the surrounding mode (§3.3)
                let mut body = Vec::new();
                self.list(&e.body, &mut body);
                out.push(Node::Group(body));
            }
        }
    }

    fn theorem_env(&mut self, def: &TheoremDef, e: &Environment, out: &mut Vec<Node>) {
        let note = match e.args.first().map(|x| &x.value) {
            Some(ArgValue::Nodes(_)) => Some(self.conv_arg(e.args.first())),
            _ => None,
        };
        let mut head = def.title.clone();
        if let Some(ctr) = &def.counter {
            let a = self.refstep(ctr, String::new());
            out.push(Node::Anchor(a));
            head.push(' ');
            head.push_str(&self.counters.the(ctr));
            if let Some(cur) = &mut self.cur {
                cur.counter = def.title.to_lowercase();
            }
        }
        let mut body = Vec::new();
        self.list(&e.body, &mut body);
        out.push(Node::Theorem(Box::new(Theorem {
            head,
            note,
            style: def.style.clone(),
            body,
        })));
    }

    // ---------------------------------------------------------------- lists

    fn list_env(
        &mut self,
        name: &str,
        kind: ListKind,
        inline: bool,
        e: &Environment,
        out: &mut Vec<Node>,
    ) {
        let ki = kind as usize;
        self.list_depth[ki] += 1;
        self.list_depth[3] += 1;
        let depth = self.list_depth[ki];
        let total = self.list_depth[3];
        // keys: defaults for this list, then the optional argument
        let mut keys: Vec<(String, String)> = Vec::new();
        let base = name.trim_end_matches('*');
        for (n, level, k) in &self.list_defaults.keys {
            let applies = n.is_empty() || n == base || n == name;
            if applies && level.is_none_or(|l| l == depth) {
                keys.extend(keyval::pairs(k));
            }
        }
        // beamer (SPEC §5.10.3): `[<+->]` is the items' default overlay specification and
        // an enumerate's other optional argument is its mini template (`[(i)]`)
        let mut beamer_spec: Option<String> = None;
        let mut mini: Option<String> = None;
        for (i, a) in e.args.iter().enumerate() {
            let Some(o) = self.arg_src(Some(a)) else {
                continue;
            };
            if self.beamer_on() {
                if let Some(sp) = o.trim().strip_prefix('<').and_then(|x| x.strip_suffix('>')) {
                    beamer_spec = Some(sp.to_string());
                    continue;
                }
                if kind == ListKind::Enumerate && !o.contains('=') && !o.trim().is_empty() {
                    mini = Some(o.trim().to_string());
                    continue;
                }
            } else if i > 0 {
                break;
            }
            keys.extend(keyval::pairs(&o));
        }
        self.beamer_list(beamer_spec, true);
        let mut opts = ListOpts {
            inline,
            ..ListOpts::default()
        };
        let mut label_tpl: Option<String> = None;
        let mut start: Option<i64> = None;
        for (k, v) in &keys {
            match k.as_str() {
                "label" => label_tpl = Some(v.clone()),
                "start" => start = v.parse().ok(),
                "noitemsep" => opts.no_item_sep = true,
                "nosep" => {
                    opts.no_item_sep = true;
                    opts.no_sep = true;
                }
                "leftmargin" => opts.left_margin = Some(v.clone()),
                "style" => opts.next_line = v == "nextline",
                "font" => opts.label_font = parse_font_decls(v),
                "labelsep" => opts.label_sep = Some(v.clone()),
                "itemsep" => opts.item_sep = Some(v.clone()),
                "topsep" => opts.top_sep = Some(v.clone()),
                _ => {}
            }
        }
        let counter = if let Some(&(_, _)) = self.new_lists.get(name) {
            format!("{name}{}", crate::counters::roman(i64::from(depth)))
        } else {
            format!("enum{}", crate::counters::roman(i64::from(depth.min(4))))
        };
        if kind == ListKind::Enumerate {
            self.counters.set(&counter, start.map_or(0, |s| s - 1));
        }
        // split the body at \item
        let mut items: Vec<Item> = Vec::new();
        let mut cur_body: Vec<NodeId> = Vec::new();
        // label, explicit, beamer: (cover of the item, alerted)
        type Cur = Option<(Vec<Node>, bool, Option<crate::beamer::Cover>, bool)>;
        let mut cur_label: Cur = None;
        let flush =
            |b: &mut Self, items: &mut Vec<Item>, cur_body: &mut Vec<NodeId>, cur: &mut Cur| {
                if let Some((mut label, explicit, cover, alert)) = cur.take() {
                    let mut nodes = Vec::new();
                    let ids = std::mem::take(cur_body);
                    b.list(&ids, &mut nodes);
                    if alert {
                        label = vec![b.beamer_alerted(label)];
                        nodes = vec![b.beamer_alerted(nodes)];
                    }
                    if let Some(cv) = cover {
                        // a covered item: from its label to the end of its text (SPEC §5.10.2)
                        let mark = |c| Node::Beamer(Box::new(crate::beamer::BNode::Cover(c)));
                        label.insert(0, mark(Some(cv)));
                        nodes.push(mark(None));
                    }
                    items.push(Item {
                        label,
                        explicit,
                        body: nodes,
                    });
                } else {
                    cur_body.clear();
                }
            };
        // the body, with beamer's `\uncover<..>{\item ..}` wrappers opened in place
        let mut queue: std::collections::VecDeque<(NodeId, Option<crate::beamer::Cover>)> =
            e.body.iter().map(|&id| (id, None)).collect();
        while let Some((id, wrap)) = queue.pop_front() {
            if self.beamer_on() {
                if let Some(inner) = self.beamer_item_wrapper(id) {
                    if let beamer::Wrapped::Shown(ids, cover) = inner {
                        for &i in ids.iter().rev() {
                            queue.push_front((i, cover.or(wrap)));
                        }
                    }
                    continue;
                }
            }
            if self.ast.command_name(id) == Some("item") {
                flush(self, &mut items, &mut cur_body, &mut cur_label);
                let NodeKind::Command(c) = self.ast.kind(id) else {
                    continue;
                };
                let c = (**c).clone();
                let label_arg = c
                    .args
                    .iter()
                    .find(|x| x.shape == ArgShape::Bracket)
                    .cloned();
                let explicit = matches!(
                    label_arg.as_ref().map(|x| &x.value),
                    Some(ArgValue::Nodes(_))
                );
                let (on, alert) = self.beamer_item_spec(&c).unwrap_or((true, false));
                let label = if explicit {
                    self.conv_arg(label_arg.as_ref())
                } else {
                    let tpl = mini
                        .as_deref()
                        .map(beamer_mini_template)
                        .or(label_tpl.clone());
                    let l = self.item_label(kind, depth, &counter, tpl.as_deref());
                    let number = (kind == ListKind::Enumerate).then(|| crate::tree::plain_text(&l));
                    match self.beamer_item_label(kind, depth, number) {
                        Some(mut b) => {
                            b.splice(0..0, l.into_iter().filter(|n| matches!(n, Node::Anchor(_))));
                            b
                        }
                        None => l,
                    }
                };
                let cover = if on { wrap } else { Some(self.beamer_cover()) };
                cur_label = Some((label, explicit, cover, alert));
            } else {
                cur_body.push(id);
            }
        }
        flush(self, &mut items, &mut cur_body, &mut cur_label);
        self.beamer_list(None, false);
        if let Some(f) = self.beamer_subbody_font(total) {
            // beamer's `itemize/enumerate subbody` fonts (SPEC §5.10.3)
            for it in &mut items {
                it.label.splice(0..0, f.iter().cloned());
                it.body.splice(0..0, f.iter().cloned());
            }
        }
        self.list_depth[ki] -= 1;
        self.list_depth[3] -= 1;
        let list = Node::List {
            kind,
            depth: (depth, total),
            items,
            opts,
        };
        match self.beamer_list_color() {
            // beamer's `\usebeamercolor[fg]{itemize/enumerate body}` puts a colour
            // whatsit before (and after) the list: the \topsep of neighbouring lists
            // add up (SPEC §5.10.3)
            Some(c) => out.push(Node::Group(vec![
                Node::Color(crate::tree::ColorDecl::Text(c)),
                list,
            ])),
            None => out.push(list),
        }
    }

    fn item_label(
        &mut self,
        kind: ListKind,
        depth: u8,
        counter: &str,
        tpl: Option<&str>,
    ) -> Vec<Node> {
        match kind {
            ListKind::Description => Vec::new(),
            ListKind::Enumerate => {
                let a = self.refstep(counter, String::new());
                let n = self.counters.get(counter);
                let text = match tpl {
                    Some(t) => expand_label_template(t, n),
                    None => match depth {
                        1 => format!("{n}."),
                        2 => format!("({})", NumStyle::Alph.format(n)),
                        3 => format!("{}.", NumStyle::Roman.format(n)),
                        _ => format!("{}.", NumStyle::AlphUpper.format(n)),
                    },
                };
                if let Some(cur) = &mut self.cur {
                    // \ref to an item prints the label without the trailing punctuation
                    cur.value = text.trim_end_matches('.').to_string();
                    if depth == 1 && tpl.is_none() {
                        cur.value = n.to_string();
                    }
                }
                let mut v = vec![Node::Anchor(a)];
                v.extend(self.label_nodes(&text));
                v
            }
            ListKind::Itemize => {
                if let Some(t) = tpl {
                    return self.label_nodes(t);
                }
                match depth {
                    1 => vec![Node::Text("•".into())],
                    2 => vec![
                        Node::Font(FontDecl::Series(Series::Bold)),
                        Node::Text("\u{2013}".into()),
                    ],
                    3 => vec![Node::Symbol {
                        font: "cmsy",
                        code: 3,
                    }],
                    _ => vec![Node::Symbol {
                        font: "cmsy",
                        code: 1,
                    }],
                }
            }
        }
    }

    /// Converts a label template text (possibly with `$\star$`) to nodes by reparsing it.
    fn label_nodes(&mut self, text: &str) -> Vec<Node> {
        // simple cases need no reparse
        if !text.contains(['\\', '$', '{']) {
            return vec![Node::Text(text.to_string())];
        }
        let (sm, ast, _) = folio_syntax::parse_str(text);
        let _ = sm;
        let mut sink = DiagSink::new();
        let ex = folio_syntax::expand(&ast, &mut sink);
        let mut sub = Builder {
            ast: &ex.ast,
            sink: &mut sink,
            opts: self.opts.clone(),
            counters: self.counters.clone(),
            class: self.class.clone(),
            settings: Settings::default(),
            registry: PackageRegistry::new(),
            labels: BTreeMap::new(),
            toc: Vec::new(),
            cur: None,
            anchors: 0,
            title: TitleData::default(),
            icml: crate::classes::IcmlState::default(),
            theorems: BTreeMap::new(),
            boxes: boxes::BoxState::default(),
            beamer: None,
            theorem_style: String::new(),
            format_undo: Vec::new(),
            toc_off: false,
            lst: listings::LstState::default(),
            list_defaults: ListDefaults::default(),
            new_lists: BTreeMap::new(),
            list_depth: [0; 4],
            column_types: BTreeMap::new(),
            in_float: None,
            float_pending_labels: Vec::new(),
            float_has_caption: false,
            sub_counter: 0,
            in_minipage: 0,
            appendix: false,
            mainmatter: true,
            language: self.language.clone(),
            subequation: None,
            warned: std::collections::BTreeSet::new(),
            index: Vec::new(),
        };
        let mut out = Vec::new();
        let children = ex.ast.root_children().to_vec();
        sub.list(&children, &mut out);
        // math inside a label refers to the sub-AST; render it as text where possible
        resolve_foreign_math(&ex.ast, &mut out);
        out
    }

    // ---------------------------------------------------------------- tabular

    fn spec_tokens(&self, ids: &[NodeId], out: &mut Vec<SpecTok>, depth: u32) {
        for &id in ids {
            match self.ast.kind(id) {
                NodeKind::Text(t) => {
                    for ch in self.s(*t).chars() {
                        out.push(SpecTok::Char(ch));
                    }
                }
                NodeKind::Group(g) => out.push(SpecTok::Group(g.clone())),
                NodeKind::Command(c) => {
                    // a command in a column spec, e.g. `>{\bfseries}` written without braces
                    out.push(SpecTok::Cmd(id, self.s(c.name).to_string()));
                }
                NodeKind::Math(_) => out.push(SpecTok::Group(vec![id])),
                _ => {}
            }
        }
        let _ = depth;
    }

    fn group_text(&self, g: &[NodeId]) -> String {
        self.src(g).trim().to_string()
    }

    /// Parses a column specification (array package syntax).
    fn parse_colspec(&mut self, ids: &[NodeId]) -> (Vec<Column>, u8, Option<Vec<Node>>) {
        let mut toks = Vec::new();
        self.spec_tokens(ids, &mut toks, 0);
        let toks = self.expand_coltypes(toks, 0);
        let mut cols: Vec<Column> = Vec::new();
        let mut rules = 0u8;
        let mut sep: Option<Vec<Node>> = None;
        let mut before: Vec<Node> = Vec::new();
        let mut i = 0;
        let take_group = |i: &mut usize, toks: &[SpecTok]| -> Option<Vec<NodeId>> {
            match toks.get(*i + 1) {
                Some(SpecTok::Group(g)) => {
                    *i += 1;
                    Some(g.clone())
                }
                _ => None,
            }
        };
        while i < toks.len() {
            match &toks[i] {
                SpecTok::Char(c) => match c {
                    'l' | 'c' | 'r' | 'X' | 'S' | 'L' | 'R' | 'C' | 'J' => {
                        let align = match c {
                            'l' | 'L' => ColAlign::Left,
                            'c' | 'C' => ColAlign::Center,
                            'r' | 'R' => ColAlign::Right,
                            'X' => ColAlign::X,
                            _ => ColAlign::Center,
                        };
                        // S[..] options
                        if *c == 'S' {
                            if let Some(SpecTok::Char('[')) = toks.get(i + 1) {
                                while i < toks.len() && !matches!(toks[i], SpecTok::Char(']')) {
                                    i += 1;
                                }
                            }
                        }
                        cols.push(Column {
                            align,
                            width: None,
                            before: std::mem::take(&mut before),
                            after: Vec::new(),
                            rules_before: rules,
                            sep_before: sep.take(),
                            numeric: *c == 'S',
                        });
                        rules = 0;
                    }
                    'p' | 'm' | 'b' => {
                        let wtext = if let Some(SpecTok::Text(t)) = toks.get(i + 1) {
                            i += 1;
                            t.clone()
                        } else {
                            let w = take_group(&mut i, &toks).unwrap_or_default();
                            self.group_text(&w)
                        };
                        cols.push(Column {
                            align: match c {
                                'm' => ColAlign::ParaMiddle,
                                'b' => ColAlign::ParaBottom,
                                _ => ColAlign::Para,
                            },
                            width: Some(LengthExpr(wtext)),
                            before: std::mem::take(&mut before),
                            after: Vec::new(),
                            rules_before: rules,
                            sep_before: sep.take(),
                            numeric: false,
                        });
                        rules = 0;
                    }
                    '|' => rules += 1,
                    '@' | '!' => {
                        let g = take_group(&mut i, &toks).unwrap_or_default();
                        let mut n = Vec::new();
                        self.list(&g, &mut n);
                        if *c == '!' {
                            // `!{..}` keeps the column separation
                            n.insert(0, Node::Kern(LengthExpr("\\tabcolsep".into())));
                            n.push(Node::Kern(LengthExpr("\\tabcolsep".into())));
                        }
                        sep = Some(n);
                    }
                    '>' => {
                        let g = take_group(&mut i, &toks).unwrap_or_default();
                        self.list(&g, &mut before);
                    }
                    '<' => {
                        let g = take_group(&mut i, &toks).unwrap_or_default();
                        let mut n = Vec::new();
                        self.list(&g, &mut n);
                        if let Some(last) = cols.last_mut() {
                            last.after = n;
                        }
                    }
                    _ => {}
                },
                SpecTok::Group(_) | SpecTok::Cmd(..) | SpecTok::Text(_) => {}
            }
            i += 1;
        }
        (cols, rules, sep)
    }

    fn expand_coltypes(&self, toks: Vec<SpecTok>, depth: u32) -> Vec<SpecTok> {
        if depth > 8 {
            return toks;
        }
        let mut out = Vec::new();
        let mut i = 0;
        let mut changed = false;
        while i < toks.len() {
            match &toks[i] {
                SpecTok::Char('*') => {
                    // *{n}{spec}
                    if let (Some(SpecTok::Group(n)), Some(SpecTok::Group(s))) =
                        (toks.get(i + 1), toks.get(i + 2))
                    {
                        let n: usize = self.group_text(n).parse().unwrap_or(1);
                        let mut inner = Vec::new();
                        self.spec_tokens(s, &mut inner, depth);
                        for _ in 0..n.min(64) {
                            out.extend(inner.iter().cloned());
                        }
                        i += 3;
                        changed = true;
                        continue;
                    }
                    out.push(toks[i].clone());
                }
                SpecTok::Char(c) if self.column_types.contains_key(c) => {
                    let (nargs, body) = self.column_types[c].clone();
                    let mut args = Vec::new();
                    let mut j = i + 1;
                    for _ in 0..nargs {
                        if let Some(SpecTok::Group(g)) = toks.get(j) {
                            args.push(self.group_text(g));
                            j += 1;
                        }
                    }
                    let mut inner = Vec::new();
                    self.spec_tokens(&body, &mut inner, depth);
                    // substitute #n in groups: represented as SubstGroup text
                    for t in inner {
                        match t {
                            SpecTok::Group(g) => {
                                let txt = self.group_text(&g);
                                if txt.contains('#') {
                                    let mut s = txt.clone();
                                    for (k, a) in args.iter().enumerate() {
                                        s = s.replace(&format!("#{}", k + 1), a);
                                    }
                                    out.push(SpecTok::Text(s));
                                } else {
                                    out.push(SpecTok::Group(g));
                                }
                            }
                            other => out.push(other),
                        }
                    }
                    i = j;
                    changed = true;
                    continue;
                }
                _ => out.push(toks[i].clone()),
            }
            i += 1;
        }
        // SpecTok::Text groups (substituted widths) become synthetic groups: handled by
        // parse_colspec through `group_text`, so convert them to Width tokens here
        let out = out;
        if changed {
            return self.expand_coltypes(out, depth + 1);
        }
        out
    }

    #[allow(clippy::too_many_lines)]
    fn tabular(&mut self, name: &str, e: &Environment) -> Option<Tabular> {
        // argument layout: tabular [pos]{spec}; tabular* {w}[pos]{spec}; tabularx {w}[pos]{spec};
        // longtable [pos]{spec}; array [pos]{spec}
        let (kind, width, pos_i, spec_i) = match name {
            "tabular*" | "tabularx" | "tabulary" => (TabularKind::Wide, 0, 1, 2),
            "longtable" => (TabularKind::Long, usize::MAX, 0, 1),
            _ => (TabularKind::Tabular, usize::MAX, 0, 1),
        };
        let width = if width == usize::MAX {
            None
        } else {
            self.arg_src(e.args.get(width)).map(LengthExpr)
        };
        let pos = self
            .arg_text(e.args.get(pos_i))
            .and_then(|s| s.chars().next())
            .unwrap_or('c');
        let spec_ids = match e.args.get(spec_i).map(|x| &x.value) {
            Some(ArgValue::Nodes(n)) => n.clone(),
            _ => Vec::new(),
        };
        let (columns, trailing_rules, trailing_sep) = self.parse_colspec(&spec_ids);
        // the spec of S columns etc. was consumed; tokens of substituted widths are Text
        let rows_id = e
            .body
            .iter()
            .copied()
            .find(|&b| matches!(self.ast.kind(b), NodeKind::Rows(_)));
        let mut rows = Vec::new();
        let mut caption = None;
        let mut head_rows = 0;
        let mut lt_seg = 0usize;
        let mut last_foot: Vec<TabRow> = Vec::new();
        let saved_float = self.in_float;
        if kind == TabularKind::Long {
            self.in_float = Some(FloatKind::Table);
            self.float_has_caption = false;
        }
        if let Some(rid) = rows_id {
            let NodeKind::Rows(rs) = self.ast.kind(rid) else {
                return None;
            };
            let rs = rs.clone();
            for r in rs {
                let NodeKind::Row(row) = self.ast.kind(r) else {
                    continue;
                };
                let row = (**row).clone();
                let mut rules = Vec::new();
                let mut cells = Vec::new();
                let mut skip_row = false;
                for (ci, &cell) in row.cells.iter().enumerate() {
                    let NodeKind::Cell(content) = self.ast.kind(cell) else {
                        continue;
                    };
                    let content = content.clone();
                    let mut ids: Vec<NodeId> = Vec::new();
                    let mut leading = true;
                    let mut skip_count = false;
                    for id in content {
                        if std::mem::take(&mut skip_count) {
                            if let NodeKind::Text(t) = self.ast.kind(id) {
                                let t = self.s(*t);
                                if t.split_once('=').is_some_and(|(a, b)| {
                                    a.bytes().all(|c| c.is_ascii_digit())
                                        && b.trim().bytes().all(|c| c.is_ascii_digit())
                                }) {
                                    continue;
                                }
                            }
                        }
                        if leading {
                            match self.ast.kind(id) {
                                // a blank line in a tabular is `\@empty` until a cell
                                // starts, so rules may follow it (SPEC §5.1)
                                NodeKind::Space | NodeKind::Comment(_) | NodeKind::ParBreak => {
                                    continue
                                }
                                NodeKind::Command(c) => {
                                    let cn = self.s(c.name).to_string();
                                    if ci == 0 {
                                        if let Some(rule) = self.rule_of(&cn, c) {
                                            rules.push(rule);
                                            continue;
                                        }
                                    }
                                    match cn.as_str() {
                                        "endfirsthead" | "endhead" | "endfoot" | "endlastfoot" => {
                                            // longtable: the first head stays; the
                                            // continuation head and foot are not set in
                                            // one-page mode; the last foot goes last
                                            match cn.as_str() {
                                                "endfirsthead" => head_rows = rows.len(),
                                                "endhead" if head_rows == 0 => {
                                                    head_rows = rows.len();
                                                }
                                                "endlastfoot" => {
                                                    let mut f =
                                                        rows.split_off(lt_seg.min(rows.len()));
                                                    last_foot.append(&mut f);
                                                }
                                                _ => rows.truncate(lt_seg.min(rows.len())),
                                            }
                                            lt_seg = rows.len();
                                            skip_row = true;
                                            continue;
                                        }
                                        "caption" => {
                                            let mut o = Vec::new();
                                            self.caption(c, &mut o);
                                            if let Some(Node::Caption(cap)) = o
                                                .iter()
                                                .find(|n| matches!(n, Node::Caption(_)))
                                                .cloned()
                                            {
                                                caption = Some(cap);
                                            }
                                            skip_row = true;
                                            continue;
                                        }
                                        "label" => {
                                            let key =
                                                self.arg_text(c.args.first()).unwrap_or_default();
                                            self.bind_label(&key);
                                            continue;
                                        }
                                        // colortbl: kept in the cell, read by the table code
                                        "rowcolor" | "rowcolors" => {
                                            ids.push(id);
                                            continue;
                                        }
                                        "count" => {
                                            // \count255=0: the register assignment is dropped
                                            skip_count = true;
                                            continue;
                                        }
                                        "noalign" => continue,
                                        _ => {}
                                    }
                                    leading = false;
                                }
                                _ => leading = false,
                            }
                        }
                        ids.push(id);
                    }
                    // \multicolumn
                    let mc = ids
                        .iter()
                        .position(|&id| matches!(self.ast.command_name(id), Some("multicolumn")));
                    if let Some(p) = mc {
                        let NodeKind::Command(c) = self.ast.kind(ids[p]) else {
                            continue;
                        };
                        let c = (**c).clone();
                        let n: usize = self
                            .arg_text(c.args.first())
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(1);
                        let spec = match c.args.get(1).map(|x| &x.value) {
                            Some(ArgValue::Nodes(n)) => n.clone(),
                            _ => Vec::new(),
                        };
                        let (sc, tr, ts) = self.parse_colspec(&spec);
                        let content = self.conv_arg(c.args.get(2));
                        cells.push(Cell {
                            content,
                            span: n.max(1),
                            spec: Some((sc, tr, ts)),
                        });
                    } else {
                        let mut content = Vec::new();
                        self.list(&ids, &mut content);
                        // trim spaces and trailing blank lines
                        while matches!(content.last(), Some(Node::Space | Node::ParBreak)) {
                            content.pop();
                        }
                        cells.push(Cell {
                            content,
                            span: 1,
                            spec: None,
                        });
                    }
                }
                let extra = row.end.and_then(|end| match self.ast.kind(end) {
                    NodeKind::Command(c) => self.arg_src(c.args.get(1)).filter(|s| !s.is_empty()),
                    _ => None,
                });
                if skip_row && cells.iter().all(|c| c.content.is_empty()) {
                    if !rules.is_empty() {
                        rows.push(TabRow {
                            rules_above: rules,
                            cells: Vec::new(),
                            extra: None,
                        });
                    }
                    continue;
                }
                // a row with only empty cells after the last \\ carries rules only
                let empty = cells.iter().all(|c| c.content.is_empty() && c.span == 1);
                if empty && row.end.is_none() {
                    rows.push(TabRow {
                        rules_above: rules,
                        cells: Vec::new(),
                        extra: None,
                    });
                    continue;
                }
                rows.push(TabRow {
                    rules_above: rules,
                    cells,
                    extra: extra.map(LengthExpr),
                });
            }
        }
        rows.append(&mut last_foot);
        if kind == TabularKind::Long {
            self.in_float = saved_float;
        }
        Some(Tabular {
            kind,
            width,
            pos,
            columns,
            trailing_rules,
            trailing_sep,
            rows,
            caption,
            head_rows,
        })
    }

    fn rule_of(&self, name: &str, c: &Command) -> Option<HRule> {
        Some(match name {
            "hline" => HRule::Hline,
            "toprule" => HRule::Top,
            "midrule" => HRule::Mid,
            "bottomrule" => HRule::Bottom,
            "addlinespace" => {
                let len = self
                    .arg_src(c.args.first())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "\\defaultaddspace".into());
                HRule::Space(LengthExpr(len))
            }
            "cline" | "cmidrule" => {
                let t = self.arg_text(c.args.last()).unwrap_or_default();
                let (a, b) = t.split_once('-').unwrap_or((&t, &t));
                // \cmidrule[w](trim){a-b}: the trim letters
                let trim = if name == "cmidrule" {
                    self.arg_text(c.args.get(1)).unwrap_or_default()
                } else {
                    String::new()
                };
                HRule::Partial {
                    from: a.trim().parse().unwrap_or(1),
                    to: b.trim().parse().unwrap_or(1),
                    booktabs: name == "cmidrule",
                    trim: (trim.contains('l'), trim.contains('r')),
                }
            }
            _ => return None,
        })
    }

    // ---------------------------------------------------------------- math

    fn math_env(&mut self, name: &str, e: &Environment) -> MathEnv {
        self.beamer_scan_math(&e.body);
        let star = name.ends_with('*');
        let base = name.trim_end_matches('*');
        let rows: Vec<Vec<NodeId>> = match e.body.first().map(|&b| self.ast.kind(b)) {
            Some(NodeKind::Rows(rs)) => rs
                .iter()
                .map(|&r| match self.ast.kind(r) {
                    NodeKind::Row(row) => {
                        let mut v = row.cells.clone();
                        v.extend(row.end);
                        v
                    }
                    _ => vec![r],
                })
                .collect(),
            _ => vec![e.body.clone()],
        };
        let per_row = matches!(
            base,
            "align" | "gather" | "flalign" | "alignat" | "eqnarray"
        );
        let mut numbers = Vec::new();
        let nrows = if per_row { rows.len() } else { 1 };
        for ri in 0..nrows {
            let ids: Vec<NodeId> = if per_row {
                rows[ri].clone()
            } else {
                rows.iter().flatten().copied().collect()
            };
            let mut labels = Vec::new();
            let mut notag = false;
            let mut tag: Option<String> = None;
            for &id in &ids {
                self.ast.walk(id, |n| {
                    if let NodeKind::Command(c) = self.ast.kind(n) {
                        match self.ast.str(c.name) {
                            "label" => {
                                if let Some(ArgValue::Nodes(k)) = c.args.first().map(|a| &a.value) {
                                    labels.push(
                                        self.ast
                                            .plain_text(k)
                                            .unwrap_or_else(|| self.src(k))
                                            .trim()
                                            .to_string(),
                                    );
                                }
                            }
                            "notag" | "nonumber" => notag = true,
                            "tag" => {
                                if let Some(ArgValue::Nodes(k)) = c.args.get(1).map(|a| &a.value) {
                                    tag = Some(self.src(k).trim().to_string());
                                }
                            }
                            _ => {}
                        }
                    }
                });
            }
            // a trailing empty row (after the last \\) gets no number
            let empty_row = per_row && ri + 1 == rows.len() && ri > 0 && {
                rows[ri].iter().all(|&c| match self.ast.kind(c) {
                    NodeKind::Cell(v) => v.is_empty(),
                    _ => false,
                })
            };
            let number = if let Some(t) = tag {
                Some(t)
            } else if star || notag || empty_row || base == "displaymath" {
                None
            } else if let Some((parent, n)) = &mut self.subequation {
                *n += 1;
                let v = format!("{}{}", parent, NumStyle::Alph.format(i64::from(*n)));
                let anchor = format!("@eq{v}");
                self.cur = Some(CurLabel {
                    value: v.clone(),
                    counter: "equation".into(),
                    name: String::new(),
                    anchor,
                });
                Some(v)
            } else {
                self.refstep("equation", String::new());
                Some(self.counters.the("equation"))
            };
            for l in labels {
                self.bind_label(&l);
            }
            numbers.push(number);
        }
        MathEnv {
            name: name.to_string(),
            body: e.body.clone(),
            numbers,
            align: per_row || base == "multline",
        }
    }
}

fn a_off(args: &[Arg]) -> usize {
    // \counterwithin* has a star argument first
    usize::from(matches!(
        args.first().map(|a| a.shape),
        Some(ArgShape::Star)
    ))
}

#[derive(Clone, Debug)]
enum SpecTok {
    Char(char),
    Group(Vec<NodeId>),
    #[allow(dead_code)] // a command in a column spec (kept for diagnostics)
    Cmd(NodeId, String),
    Text(String),
}

fn german_shorthands(t: &str) -> String {
    if !t.contains('"') {
        return t.to_string();
    }
    let mut out = String::new();
    let mut it = t.chars().peekable();
    while let Some(c) = it.next() {
        if c == '"' {
            match it.peek().copied() {
                Some('`') => {
                    it.next();
                    out.push('\u{201e}');
                }
                Some('\'') => {
                    it.next();
                    out.push('\u{201c}');
                }
                Some(v @ ('a' | 'o' | 'u' | 'A' | 'O' | 'U')) => {
                    it.next();
                    out.push(compose(v, '\u{308}').unwrap_or(v));
                }
                Some('s') => {
                    it.next();
                    out.push('ß');
                }
                Some('-') => {
                    it.next();
                    out.push('\u{ad}');
                }
                _ => out.push('"'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn text_font_command(name: &str) -> Option<FontDecl> {
    Some(match name {
        "textbf" => FontDecl::Series(Series::Bold),
        "textmd" => FontDecl::Series(Series::Medium),
        "textit" => FontDecl::Shape(Shape::Italic),
        "textsl" => FontDecl::Shape(Shape::Slanted),
        "textsc" => FontDecl::Shape(Shape::SmallCaps),
        "textup" => FontDecl::Shape(Shape::Upright),
        "texttt" => FontDecl::Family(Family::Mono),
        "textsf" => FontDecl::Family(Family::Sans),
        "textrm" => FontDecl::Family(Family::Roman),
        "textnormal" => FontDecl::Normal,
        "emph" => FontDecl::Emph,
        _ => return None,
    })
}

fn font_declaration(name: &str) -> Option<FontDecl> {
    Some(match name {
        "bfseries" | "bf" | "boldmath" => FontDecl::Series(Series::Bold),
        "mdseries" => FontDecl::Series(Series::Medium),
        "itshape" | "it" => FontDecl::Shape(Shape::Italic),
        "slshape" | "sl" => FontDecl::Shape(Shape::Slanted),
        "scshape" | "sc" => FontDecl::Shape(Shape::SmallCaps),
        "upshape" => FontDecl::Shape(Shape::Upright),
        "ttfamily" | "tt" => FontDecl::Family(Family::Mono),
        "sffamily" | "sf" => FontDecl::Family(Family::Sans),
        "rmfamily" | "rm" => FontDecl::Family(Family::Roman),
        "normalfont" => FontDecl::Normal,
        "em" => FontDecl::Emph,
        _ => return None,
    })
}

/// Parses `\sffamily\bfseries` into declarations.
fn parse_font_decls(s: &str) -> Vec<FontDecl> {
    let mut out = Vec::new();
    for part in s.split('\\') {
        let p = part.trim();
        if let Some(d) = font_declaration(p) {
            out.push(d);
        } else if let Some(sz) = Size::from_command(p) {
            out.push(FontDecl::Size(sz));
        }
    }
    out
}

/// beamer's enumerate mini template (`(i)`, `a)`, `1.`, SPEC §5.10.3) as an enumitem
/// label template: its first `1`, `a`, `A`, `i` or `I` is the counter.
fn beamer_mini_template(t: &str) -> String {
    let mut out = String::new();
    let mut done = false;
    for ch in t.chars() {
        let rep = match ch {
            '1' => Some("\\arabic*"),
            'a' => Some("\\alph*"),
            'A' => Some("\\Alph*"),
            'i' => Some("\\roman*"),
            'I' => Some("\\Roman*"),
            _ => None,
        };
        match rep {
            Some(r) if !done => {
                out.push_str(r);
                done = true;
            }
            _ => out.push(ch),
        }
    }
    out
}

/// Expands an enumitem label template (`(\alph*)`, `Step \arabic*:`) for item `n`.
pub fn expand_label_template(t: &str, n: i64) -> String {
    let mut s = t.to_string();
    for (cmd, st) in [
        ("\\arabic*", NumStyle::Arabic),
        ("\\alph*", NumStyle::Alph),
        ("\\Alph*", NumStyle::AlphUpper),
        ("\\roman*", NumStyle::Roman),
        ("\\Roman*", NumStyle::RomanUpper),
    ] {
        s = s.replace(cmd, &st.format(n));
        let braced = format!("{}{{*}}", cmd.trim_end_matches('*'));
        s = s.replace(&braced, &st.format(n));
    }
    s
}

fn is_length_register(name: &str) -> bool {
    matches!(
        name,
        "parindent"
            | "parskip"
            | "baselineskip"
            | "leftskip"
            | "rightskip"
            | "tabcolsep"
            | "arraycolsep"
            | "fboxsep"
            | "fboxrule"
            | "columnsep"
            | "itemsep"
            | "topsep"
            | "labelsep"
            | "emergencystretch"
            | "hfuzz"
            | "vfuzz"
            | "lineskip"
            | "abovedisplayskip"
            | "belowdisplayskip"
            | "parfillskip"
    )
}

/// The level of LaTeX's `\@listi`..`\@listvi`.
fn list_level(name: &str) -> Option<u8> {
    Some(match name {
        "@listi" => 1,
        "@listii" => 2,
        "@listiii" => 3,
        "@listiv" => 4,
        "@listv" => 5,
        "@listvi" => 6,
        _ => return None,
    })
}

/// The `\topsep`, `\parsep`, `\itemsep` and `\partopsep` assignments of a `\@listii` body
/// (`\topsep 2\p@ \@plus 1\p@`, `\itemsep \parsep`): name and glue text, or `\parsep`
/// for a reference to another parameter of the level.
fn list_def_params(src: &str) -> Vec<(String, String)> {
    let s = src
        .replace("\\p@", "pt ")
        .replace("\\@plus", " plus ")
        .replace("\\@minus", " minus ")
        .replace("\\z@", "0pt ");
    let mut out = Vec::new();
    for name in ["topsep", "parsep", "itemsep", "partopsep"] {
        let pat = format!("\\{name}");
        let mut rest = s.as_str();
        while let Some(i) = rest.find(&pat) {
            let after = &rest[i + pat.len()..];
            rest = after;
            if after.starts_with(|c: char| c.is_ascii_alphabetic()) {
                continue; // a longer name
            }
            let after = after.trim_start().trim_start_matches('=').trim_start();
            let v = if let Some(r) = after.strip_prefix('\\') {
                let n: String = r.chars().take_while(char::is_ascii_alphabetic).collect();
                format!("\\{n}")
            } else {
                let end = after.find('\\').unwrap_or(after.len());
                after[..end].trim().to_string()
            };
            if !v.is_empty() {
                out.push((name.to_string(), v));
            }
        }
    }
    out
}

/// The value of an integer paragraph parameter assignment (`\widowpenalty=10000`) that
/// the line breaker reads (SPEC §5.1).
fn int_param(name: &str, v: &str) -> Option<i64> {
    let known = matches!(
        name,
        "tolerance"
            | "pretolerance"
            | "looseness"
            | "hyphenpenalty"
            | "exhyphenpenalty"
            | "clubpenalty"
            | "widowpenalty"
            | "brokenpenalty"
            | "linepenalty"
            | "interlinepenalty"
    );
    if !known {
        return None;
    }
    v.trim().parse::<i64>().ok()
}

/// xspace's `\xspace` (SPEC §5.8): a space unless the next item is punctuation
/// (``,.'/?;:!~-)``), a space or tie, a group, a footnote mark, or the end of the list
/// (a closing brace).
fn xspace_wants_space(ast: &folio_syntax::Ast, next: Option<NodeId>) -> bool {
    let Some(next) = next else { return false };
    match ast.kind(next) {
        NodeKind::Text(t) => !ast
            .str(*t)
            .starts_with([',', '.', '\'', '/', '?', ';', ':', '!', '~', '-', ')']),
        NodeKind::Command(c) => !matches!(
            ast.str(c.name),
            " " | "/" | "footnote" | "footnotemark" | "xspace" | "space" | "egroup" | "bgroup"
        ),
        NodeKind::Space | NodeKind::Tilde | NodeKind::Group(_) | NodeKind::ParBreak => false,
        _ => true,
    }
}

fn is_register(name: &str) -> bool {
    is_length_register(name)
        || matches!(
            name,
            "count"
                | "dimen"
                | "skip"
                | "toks"
                | "tolerance"
                | "pretolerance"
                | "hbadness"
                | "vbadness"
                | "looseness"
                | "hyphenpenalty"
                | "exhyphenpenalty"
                | "clubpenalty"
                | "widowpenalty"
                | "brokenpenalty"
                | "linepenalty"
                | "interlinepenalty"
                | "displaywidowpenalty"
                | "binoppenalty"
                | "relpenalty"
                | "uchyph"
                | "lefthyphenmin"
                | "righthyphenmin"
                | "hsize"
                | "vsize"
                | "maxdepth"
                | "topskip"
                | "mathsurround"
                | "spaceskip"
                | "xspaceskip"
                | "language"
        )
}

fn is_silent_command(name: &str) -> bool {
    matches!(
        name,
        "newcounter"
            // the `\verbatim`/`\endverbatim` of a user verbatim environment (its body is
            // the raw text, §2.5)
            | "verbatim"
            | "endverbatim"
            | "VerbatimEnvironment"
            | "setlength"
            | "addtolength"
            | "settowidth"
            | "input"
            | "include"
            | "includeonly"
            | "ProvidesPackage"
            | "FolioRegion"
            | "FolioEndRegion"
            | "ProvidesClass"
            | "ProvidesFile"
            | "NeedsTeXFormat"
            | "DeclareTextSymbol"
            | "DeclareTextAccent"
            | "DeclareTextCommand"
            | "ProvideTextCommand"
            | "DeclareTextCommandDefault"
            | "ProvideTextCommandDefault"
            | "DeclareTextSymbolDefault"
            | "DeclareTextAccentDefault"
            | "UndeclareTextCommand"
            | "DeclareTextComposite"
            | "DeclareTextCompositeCommand"
            | "DeclareFontEncoding"
            | "DeclareFontFamily"
            | "DeclareFontShape"
            | "DeclareFontSubstitution"
            | "DeclareFontEncodingDefaults"
            | "DeclareSymbolFont"
            | "DeclareMathAlphabet"
            | "DeclareErrorFont"
            | "SetSymbolFont"
            | "SetMathAlphabet"
            | "DeclareSymbolFontAlphabet"
            | "DeclareMathVersion"
            | "addtocontents"
            | "bibitem"
            | "newlength"
            | "DeclareMathOperator"
            | "newcommand"
            | "renewcommand"
            | "providecommand"
    )
}

/// Math nodes from a label sub-AST can't be referenced from the document's AST; replace
/// the common symbols by [`Node::Symbol`]s.
fn resolve_foreign_math(ast: &Ast, out: &mut [Node]) {
    for n in out.iter_mut() {
        match n {
            Node::Math { body, .. } => {
                let mut syms = Vec::new();
                for &id in body.iter() {
                    if let NodeKind::MathSymbol { name, .. } = ast.kind(id) {
                        syms.push(ast.str(*name).to_string());
                    }
                }
                if let Some((font, code)) = syms.first().and_then(|s| crate::math::text_symbol(s)) {
                    *n = Node::Symbol { font, code };
                    continue;
                }
                *n = match syms.first().map(String::as_str) {
                    Some("star") => Node::Symbol {
                        font: "cmmi",
                        code: 63,
                    },
                    Some("bullet") => Node::Symbol {
                        font: "cmsy",
                        code: 15,
                    },
                    Some("ast") => Node::Symbol {
                        font: "cmsy",
                        code: 3,
                    },
                    Some("circ") => Node::Symbol {
                        font: "cmsy",
                        code: 14,
                    },
                    Some("diamond") => Node::Symbol {
                        font: "cmsy",
                        code: 5,
                    },
                    Some("cdot") => Node::Symbol {
                        font: "cmsy",
                        code: 1,
                    },
                    Some("triangleright") => Node::Symbol {
                        font: "cmmi",
                        code: 46,
                    },
                    Some("checkmark") => Node::Symbol {
                        font: "msam",
                        code: 88,
                    },
                    _ => Node::Text(String::new()),
                };
            }
            Node::Group(c) | Node::Inline(c) => resolve_foreign_math(ast, c),
            _ => {}
        }
    }
}

/// Access for package modules (siunitx needs argument text).
pub(crate) trait BuilderAccess {
    fn text_of(&self, a: Option<&Arg>) -> Option<String>;
}

impl BuilderAccess for Builder<'_> {
    fn text_of(&self, a: Option<&Arg>) -> Option<String> {
        self.arg_src(a)
    }
}

// ------------------------------------------------- class-author subset (SPEC §5.8)

/// The text of the kernel's size macros and registers (`\@xpt` → `10`, `\p@` → `pt`).
fn kernel_constant(name: &str) -> Option<&'static str> {
    Some(match name {
        "@vpt" | "vpt" => "5",
        "@vipt" | "vipt" => "6",
        "@viipt" | "viipt" => "7",
        "@viiipt" | "viiipt" => "8",
        "@ixpt" | "ixpt" => "9",
        "@xpt" | "xpt" => "10",
        "@xipt" | "xipt" => "10.95",
        "@xiipt" | "xiipt" => "12",
        "@xivpt" | "xivpt" => "14.4",
        "@xviipt" | "xviipt" => "17.28",
        "@xxpt" | "xxpt" => "20.74",
        "@xxvpt" | "xxvpt" => "24.88",
        "p@" => "pt",
        "z@" => "0pt",
        "@plus" => " plus ",
        "@minus" => " minus ",
        _ => return None,
    })
}

/// Replaces the kernel constants in printed source.
fn replace_constants(src: &str) -> String {
    let mut out = String::new();
    let mut rest = src;
    while let Some(i) = rest.find('\\') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let n = after
            .find(|c: char| !(c.is_ascii_alphabetic() || c == '@'))
            .unwrap_or(after.len());
        match kernel_constant(&after[..n]) {
            Some(t) if n > 0 => out.push_str(t),
            _ => {
                out.push('\\');
                out.push_str(&after[..n]);
            }
        }
        rest = &after[n..];
    }
    out.push_str(rest);
    out
}

impl Builder<'_> {
    /// A size or heading definition that replaces a native table (§5.8).
    fn native_table_definition(&mut self, name: &str, body: &[NodeId]) {
        let find = |ids: &[NodeId], names: &[&str]| {
            ids.iter().copied().find(|&n| {
                matches!(self.ast.kind(n), NodeKind::Command(c) if names.contains(&self.s(c.name)))
            })
        };
        if let Some(size) = Size::from_command(name) {
            let Some(id) = find(body, &["@setfontsize", "@setsize", "fontsize"]) else {
                return;
            };
            let NodeKind::Command(c) = self.ast.kind(id) else {
                return;
            };
            let arg = |i: usize| {
                self.arg_src(c.args.get(i)).map(|s| {
                    replace_constants(&s)
                        .trim()
                        .trim_end_matches("pt")
                        .trim()
                        .to_string()
                })
            };
            let (sz, skip) = match self.s(c.name) {
                "@setfontsize" => (arg(1), arg(2)),
                "@setsize" => (arg(3), arg(1)),
                _ => (arg(0), arg(1)),
            };
            let to_sp = |v: Option<String>| -> Option<i32> {
                let v = v?;
                folio_layout::Scaled::parse(&format!("{v}pt")).map(|s| s.0)
            };
            if let (Some(a), Some(b)) = (to_sp(sz), to_sp(skip)) {
                self.settings.size_overrides.insert(size.index(), (a, b));
            }
            if size == Size::Normal {
                self.display_skips(body);
            }
            return;
        }
        // \@startsection{name}{level}{indent}{beforeskip}{afterskip}{style}
        let Some(id) = find(body, &["@startsection"]) else {
            return;
        };
        let NodeKind::Command(c) = self.ast.kind(id) else {
            return;
        };
        let a = |i: usize| self.arg_src(c.args.get(i)).unwrap_or_default();
        let Ok(level) = a(1).trim().parse::<i32>() else {
            return;
        };
        let indent = folio_layout::Scaled::parse(replace_constants(&a(2)).trim())
            .unwrap_or(folio_layout::Scaled::ZERO);
        let Some((before, _)) = crate::class::startsection_skip(&replace_constants(&a(3))) else {
            return;
        };
        let Some((after, neg_after)) = crate::class::startsection_skip(&replace_constants(&a(4)))
        else {
            return;
        };
        let style = a(5);
        let mut size = Size::Normal;
        for w in style.split('\\') {
            let w = w.trim().trim_end_matches(['{', '}']);
            if let Some(s) = Size::from_command(w) {
                size = s;
            }
        }
        let has = |k: &[&str]| {
            style
                .split(|c: char| c == '\\' || c.is_whitespace() || c == '{' || c == '}')
                .any(|w| k.contains(&w))
        };
        let st = crate::class::SectionStyle {
            indent,
            before,
            after,
            size,
            bold: has(&["bf", "bfseries", "textbf"]),
            run_in: neg_after,
            raggedright: has(&["raggedright"]),
            small_caps: has(&["sc", "scshape", "textsc"]),
            centered: has(&["centering"]),
            italic: has(&["itshape", "it", "textit"]),
            sans: has(&["sffamily", "sf", "textsf"]),
            ..crate::class::SectionStyle::default()
        };
        self.settings.section_styles.insert(level, st);
    }

    /// `\abovedisplayskip 7\p@ ...` in a `\normalsize` definition: preamble lengths.
    fn display_skips(&mut self, body: &[NodeId]) {
        let src = replace_constants(&self.src(body));
        let mut prev: BTreeMap<String, String> = BTreeMap::new();
        let mut pending: Option<String> = None;
        for part in src.split('\\').skip(1) {
            let n = part
                .find(|c: char| !c.is_ascii_alphabetic())
                .unwrap_or(part.len());
            let (name, val) = part.split_at(n);
            let val = val.trim();
            if let Some(target) = pending.take() {
                // `\belowdisplayskip \abovedisplayskip`: copy that skip's value
                if let Some(pv) = prev.get(name) {
                    let pv = pv.clone();
                    self.settings.lengths.push((target, LengthExpr(pv), false));
                }
            }
            if !name.ends_with("skip") {
                continue;
            }
            if val.is_empty() {
                pending = Some(name.to_string());
            } else {
                self.settings
                    .lengths
                    .push((name.to_string(), LengthExpr(val.to_string()), false));
                prev.insert(name.to_string(), val.to_string());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s5_4_enumitem_label_templates() {
        assert_eq!(expand_label_template("(\\alph*)", 3), "(c)");
        assert_eq!(expand_label_template("Step \\arabic*:", 2), "Step 2:");
        assert_eq!(expand_label_template("\\roman*.", 2), "ii.");
    }

    #[test]
    fn today_in_languages() {
        assert_eq!(today("english", (1970, 1, 1)), "January 1, 1970");
        assert_eq!(today("ngerman", (1970, 1, 1)), "1. Januar 1970");
        assert_eq!(today("french", (1970, 1, 1)), "1er janvier 1970");
    }
}
