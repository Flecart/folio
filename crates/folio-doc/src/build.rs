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
use crate::packages::{self, Call, EnvCall, Load};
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

pub(crate) mod bib;
mod boxreg;
pub(crate) mod redefs;

/// The special characters of `\index` arguments, as a makeindex style (`.ist`) sets
/// them (SPEC §7, D-084): `sort@display!sub|encap`, `"` quoting the next one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndexStyle {
    /// Separates the sort key from the display text (`actual`, default `@`).
    pub actual: char,
    /// Separates the levels (`level`, default `!`).
    pub level: char,
    /// Starts the page encapsulator (`encap`, default `|`).
    pub encap: char,
    /// Quotes the next character (`quote`, default `"`).
    pub quote: char,
}

impl Default for IndexStyle {
    fn default() -> Self {
        IndexStyle {
            actual: '@',
            level: '!',
            encap: '|',
            quote: '"',
        }
    }
}

impl IndexStyle {
    /// Reads the `actual`, `level`, `encap` and `quote` keys of a makeindex style
    /// file (`actual '?'`); every other key, and anything malformed, keeps its
    /// default.
    #[must_use]
    pub fn parse(ist: &str) -> IndexStyle {
        let mut st = IndexStyle::default();
        for line in ist.lines() {
            let line = line.split('%').next().unwrap_or("").trim();
            let mut it = line.splitn(2, char::is_whitespace);
            let (Some(key), Some(val)) = (it.next(), it.next()) else {
                continue;
            };
            let val = val.trim();
            let c = match val.as_bytes() {
                [b'\'', b'\\', c, b'\''] => char::from(*c),
                [b'\'', c, b'\''] => char::from(*c),
                _ => continue,
            };
            match key {
                "actual" => st.actual = c,
                "level" => st.level = c,
                "encap" => st.encap = c,
                "quote" => st.quote = c,
                _ => {}
            }
        }
        st
    }
}

/// Options of the builder.
#[derive(Clone, Debug)]
pub struct BuildOptions {
    /// The date `\today` prints, as (year, month, day).
    pub today: (i32, u32, u32),
    /// The makeindex style the index entries are read with (SPEC §7, D-084).
    pub index_style: IndexStyle,
    /// The byte range of the `\bibliography` whose `.bbl` text the source has right
    /// after it (SPEC §7.1 "Speculation"): it records the request and adds no node.
    pub bbl_after: Option<(u32, u32)>,
    /// Record `SyncTeX` points ([`Node::Sync`], SPEC §9.4) before words that follow a
    /// space or start a paragraph, and at heading titles.
    pub sync: bool,
}

impl Default for BuildOptions {
    fn default() -> Self {
        BuildOptions {
            today: (1970, 1, 1),
            index_style: IndexStyle::default(),
            bbl_after: None,
            sync: false,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct TheoremDef {
    counter: Option<String>,
    title: String,
    style: String,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ListDefaults {
    /// enumitem `\setlist[name]{keys}` per list name ("" = all lists), with level.
    pub(crate) keys: Vec<(String, Option<u8>, String)>,
}

#[derive(Clone, Debug)]
pub(crate) struct CurLabel {
    value: String,
    counter: String,
    name: String,
    #[allow(dead_code)] // kept for the hyperref anchor of the label target
    anchor: String,
}

/// The builder state.
pub(crate) struct Builder<'a> {
    pub(crate) ast: &'a Ast,
    pub(crate) sink: &'a mut DiagSink,
    pub(crate) opts: BuildOptions,
    pub(crate) counters: Counters,
    pub(crate) class: ClassInfo,
    pub(crate) settings: Settings,
    pub(crate) labels: BTreeMap<String, LabelInfo>,
    pub(crate) toc: Vec<TocEntry>,
    pub(crate) cur: Option<CurLabel>,
    pub(crate) anchors: u32,
    /// Inside the spliced `.bbl` text (`\FolioRegion{bbl}`, SPEC §7.1).
    pub(crate) in_bbl: bool,
    pub(crate) title: TitleData,
    pub(crate) theorems: BTreeMap<String, TheoremDef>,
    pub(crate) theorem_style: String,
    /// amsthm `\newtheoremstyle` definitions by name.
    pub(crate) thm_styles: BTreeMap<String, crate::tree::ThmStyle>,
    /// Undo log of `\thex` redefinitions per open group (they are local, SPEC §5.4).
    pub(crate) format_undo: Vec<Vec<(String, Vec<FmtPart>)>>,
    /// Undo log of `\baselinestretch` redefinitions in open groups: the group depth
    /// (`format_undo.len()`) and the value before (SPEC §6.1).
    stretch_undo: Vec<(usize, Option<String>)>,
    /// Per open `\begingroup`: whether `\let\clearpage\relax` was given in it.
    noclear_groups: Vec<bool>,
    /// `\let\oldthebibliography=\thebibliography`: environment names that are another
    /// environment's (SPEC §4.3).
    env_aliases: BTreeMap<String, String>,
    /// `\addcontentsline` is redefined to do nothing (`\renewcommand{\addcontentsline}[3]{}`):
    /// headings and captions write no contents entries (SPEC §5.4).
    pub(crate) toc_off: bool,
    pub(crate) list_defaults: ListDefaults,
    pub(crate) new_lists: BTreeMap<String, (ListKind, u8)>,
    pub(crate) list_depth: [u8; 4],
    /// Converting the argument of `\title` or `\author` (where `\thanks` marks a note).
    pub(crate) in_title_arg: bool,
    /// The keys of a kernel `list` environment (from its declarations) for the next
    /// [`Self::list_env`], which then reads no options from the arguments.
    pub(crate) list_preset: Option<ListPreset>,
    pub(crate) column_types: BTreeMap<char, (usize, Vec<NodeId>)>,
    pub(crate) in_float: Option<FloatKind>,
    pub(crate) float_pending_labels: Vec<(String, Span)>,
    pub(crate) float_has_caption: bool,
    pub(crate) sub_counter: u32,
    pub(crate) in_minipage: u32,
    pub(crate) appendix: bool,
    pub(crate) mainmatter: bool,
    pub(crate) language: String,
    /// Sectioning commands redefined through `\@startsection` at another level
    /// (`\renewcommand\paragraph{\@startsection{paragraph}{5}..}`, SPEC §5.8).
    pub(crate) heading_levels: BTreeMap<String, i32>,
    pub(crate) subequation: Option<(String, u32)>,
    pub(crate) warned: std::collections::BTreeSet<String>,
    pub(crate) index: Vec<crate::tree::IndexEntry>,
    /// The package modules' typed state (ADR-0008, `packages::State`).
    pub(crate) pkg: packages::State,
    /// Redefinitions of natively implemented kernel commands (SPEC §5.8
    /// "Redefinitions", `build/redefs.rs`).
    pub(crate) redefs: Vec<redefs::Redef>,
    /// The kernel parameters before the first redefinition in an open group (group
    /// depth, value): a `\maketitle`'s local `\def\@makefnmark` ends with its group.
    pub(crate) kernel_undo: Vec<(usize, crate::tree::KernelRedefs)>,
    /// [`Self::label_nodes`]'s expanded snippets by text: parsing and expanding a
    /// snippet starts from a fresh state, so its result depends on the text only (an
    /// index entry's text recurs throughout a manual).
    snippets: std::collections::HashMap<String, std::rc::Rc<Ast>>,
    /// [`Self::index_nodes`]'s display texts built without reading a counter, with the
    /// class and language they were built with.
    index_memo: std::collections::HashMap<String, (ClassInfo, String, Vec<Node>)>,
    /// The document's index snippets were prefetched ([`Self::index_nodes`]).
    index_prefetched: bool,
}

impl<'a> Builder<'a> {
    /// A builder in its initial state (an `article`, default settings).
    fn new(ast: &'a Ast, sink: &'a mut DiagSink, opts: BuildOptions) -> Builder<'a> {
        Builder::with_counters(ast, sink, opts, Counters::article())
    }

    /// [`Builder::new`] with `counters` in place of the `article` ones.
    fn with_counters(
        ast: &'a Ast,
        sink: &'a mut DiagSink,
        opts: BuildOptions,
        counters: Counters,
    ) -> Builder<'a> {
        Builder {
            ast,
            sink,
            opts,
            in_bbl: false,
            counters,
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
            labels: BTreeMap::new(),
            toc: Vec::new(),
            cur: None,
            anchors: 0,
            title: TitleData::default(),
            theorems: BTreeMap::new(),
            theorem_style: String::new(),
            thm_styles: BTreeMap::new(),
            format_undo: Vec::new(),
            stretch_undo: Vec::new(),
            noclear_groups: Vec::new(),
            env_aliases: BTreeMap::new(),
            toc_off: false,
            list_defaults: ListDefaults::default(),
            new_lists: BTreeMap::new(),
            list_depth: [0; 4],
            in_title_arg: false,
            list_preset: None,
            column_types: BTreeMap::new(),
            in_float: None,
            float_pending_labels: Vec::new(),
            float_has_caption: false,
            sub_counter: 0,
            in_minipage: 0,
            appendix: false,
            mainmatter: true,
            language: "english".into(),
            heading_levels: BTreeMap::new(),
            subequation: None,
            warned: std::collections::BTreeSet::new(),
            index: Vec::new(),
            pkg: packages::State::default(),
            redefs: Vec::new(),
            kernel_undo: Vec::new(),
            snippets: std::collections::HashMap::new(),
            index_memo: std::collections::HashMap::new(),
            index_prefetched: false,
        }
    }
}

/// Whether a label or index text needs parsing (has a command, math or a group).
fn needs_reparse(text: &str) -> bool {
    text.contains(['\\', '$', '{'])
}

/// Parses and expands a snippet from a fresh state ([`Builder::label_nodes`]).
fn expand_snippet(text: &str) -> Ast {
    let (_, ast, _) = folio_syntax::parse_str(text);
    folio_syntax::expand_snippet(&ast, &mut DiagSink::new()).ast
}

/// The levels of an `\index` argument in makeindex syntax, `sort@display!sub|encap`
/// (`"` quotes the next character), with the characters of `st`: (sort key, display
/// text) per level, and the encapsulator.
fn index_levels(raw: &str, st: IndexStyle) -> (Vec<(String, String)>, Option<String>) {
    let mut levels_raw: Vec<String> = vec![String::new()];
    let mut encap: Option<String> = None;
    let mut depth = 0i32;
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            c if c == st.quote => {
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
            c if c == st.level && depth == 0 => levels_raw.push(String::new()),
            c if c == st.encap && depth == 0 => {
                encap = Some(chars.by_ref().collect());
            }
            _ => {
                if let Some(l) = levels_raw.last_mut() {
                    l.push(c);
                }
            }
        }
    }
    let levels = levels_raw
        .into_iter()
        .map(|l| match l.split_once(st.actual) {
            Some((s, d)) => (s.trim().to_string(), d.trim().to_string()),
            None => (l.trim().to_string(), l.trim().to_string()),
        })
        .collect();
    (levels, encap)
}

/// Builds the document tree from an expanded AST.
pub fn build(ast: &Ast, opts: BuildOptions, sink: &mut DiagSink) -> Document {
    let today = opts.today;
    let mut b = Builder::new(ast, sink, opts);
    b.theorem_style = "plain".into();
    b.settings = Settings {
        encoding: "OT1".into(),
        language: "english".into(),
        page_style: "plain".into(),
        today,
        ..Settings::default()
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
                // amsart's \enddoc@text: the address block
                crate::packages::amsart::end_document(&mut b, &mut out);
                // a preamble `\markboth`/`\markright` is a `\mark` on the main vertical
                // list before the document (IEEE journals set their running heads so)
                let marks = scratch.iter().filter(|n| matches!(n, Node::Mark { .. }));
                body = marks.cloned().chain(out).collect();
            }
        }
    }
    b.beamer_finish(&mut body);
    b.report_redefinitions();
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

/// A kernel `list`'s keys (from its declarations) and its default label.
pub(crate) type ListPreset = (Vec<(String, String)>, Option<String>);

/// The list parameters a kernel `list` environment's declarations set, as enumitem
/// keys: `\setlength{\leftmargin}{1cm}`, `\setlength\rightmargin{..}`,
/// `\leftmargin=1cm` (`leftmargin`, `rightmargin`, `itemsep`, `topsep`, `labelsep`).
pub(crate) fn list_decls(src: &str) -> Vec<(String, String)> {
    const NAMES: [&str; 5] = ["leftmargin", "rightmargin", "itemsep", "topsep", "labelsep"];
    let mut out = Vec::new();
    let group = |s: &str| -> Option<(String, usize)> {
        // `{x}` or `\x`: the text and the bytes used
        let t = s.trim_start();
        let skip = s.len() - t.len();
        if let Some(r) = t.strip_prefix('{') {
            let mut depth = 1;
            for (i, c) in r.char_indices() {
                match c {
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some((r[..i].trim().to_string(), skip + i + 2));
                        }
                    }
                    _ => {}
                }
            }
            None
        } else if let Some(r) = t.strip_prefix('\\') {
            let n = r
                .find(|c: char| !c.is_ascii_alphabetic())
                .unwrap_or(r.len());
            Some((format!("\\{}", &r[..n]), skip + 1 + n))
        } else {
            None
        }
    };
    let mut rest = src;
    while let Some(i) = rest.find('\\') {
        rest = &rest[i + 1..];
        let n = rest
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        let (cmd, after) = rest.split_at(n);
        if cmd == "setlength" {
            if let Some((reg, used)) = group(after) {
                if let Some((val, used2)) = group(&after[used..]) {
                    let reg = reg.trim_start_matches('\\');
                    if NAMES.contains(&reg) {
                        out.push((reg.to_string(), val));
                    }
                    rest = &after[used + used2..];
                    continue;
                }
            }
        } else if NAMES.contains(&cmd) {
            // `\leftmargin=1cm` / `\leftmargin 1cm`: up to the next command or brace
            let v = after.trim_start().trim_start_matches('=');
            let end = v.find(['\\', '}', '{']).unwrap_or(v.len());
            let val = v[..end].trim();
            if !val.is_empty() {
                out.push((cmd.to_string(), val.to_string()));
            }
        }
        rest = after;
    }
    out
}

/// Text with interword spaces as nodes.
pub(crate) fn words_nodes(s: &str) -> Vec<Node> {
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
    let mut b = Builder::new(ast, &mut sink, BuildOptions::default());
    let mut out = Vec::new();
    b.list(ids, &mut out);
    out
}

// ---------------------------------------------------------------- helpers

/// The printed characters of a `\tag{..}` that holds formulas or commands (SPEC §5.6):
/// text, the characters of formulas (scripts after their base), and the arguments of commands
/// (`\mathsf{loop}` gives `loop`); a command without arguments prints nothing.
fn tag_text(ast: &Ast, ids: &[NodeId], out: &mut String, depth: u32) {
    if depth > 32 {
        return;
    }
    for &id in ids {
        match ast.kind(id) {
            NodeKind::Text(s) => out.push_str(ast.str(*s)),
            NodeKind::Space | NodeKind::Tilde => out.push(' '),
            NodeKind::MathChar { ch, .. } => out.push(*ch),
            NodeKind::Group(ch) => tag_text(ast, ch, out, depth + 1),
            NodeKind::Math(m) => tag_text(ast, &m.body, out, depth + 1),
            NodeKind::Scripts(sc) => {
                if let Some(b) = sc.base {
                    tag_text(ast, &[b], out, depth + 1);
                }
                for v in [&sc.sub, &sc.sup].into_iter().flatten() {
                    tag_text(ast, v, out, depth + 1);
                }
                for _ in 0..sc.primes {
                    out.push('\'');
                }
            }
            NodeKind::Command(c) => {
                for a in &c.args {
                    if let Some(n) = a.nodes() {
                        tag_text(ast, n, out, depth + 1);
                    }
                }
            }
            _ => {}
        }
    }
}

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
        "ALG@name" => "Algorithm",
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

/// `true` if one of the kernel's name tests, which run after module dispatch, claims
/// `name` (font commands, accents, text symbols, `\hspace` aliases; ADR-0008).
#[cfg(test)]
pub(crate) fn kernel_claims(name: &str) -> bool {
    text_font_command(name).is_some()
        || font_declaration(name).is_some()
        || Size::from_command(name).is_some()
        || unicode_accent(name).is_some()
        || text_symbol(name).is_some()
        || hspace_of(name).is_some_and(|_| !matches!(name, "quad" | "qquad" | "enskip"))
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
    pub(crate) fn s(&self, sym: folio_syntax::Sym) -> &str {
        self.ast.str(sym)
    }

    pub(crate) fn src(&self, ids: &[NodeId]) -> String {
        folio_syntax::print_nodes(self.ast, ids)
    }

    pub(crate) fn arg_src(&self, a: Option<&Arg>) -> Option<String> {
        match &a?.value {
            ArgValue::Nodes(n) => Some(self.src(n).trim().to_string()),
            ArgValue::Verbatim(s) => Some(self.s(*s).to_string()),
            _ => None,
        }
    }

    /// The text of a running-head mark: the argument typeset as plain text, so that
    /// `\MakeLowercase{\textit{et al.}}` gives `et al.` (SPEC §5.6).
    fn mark_text(&mut self, a: Option<&Arg>) -> String {
        let raw = self.arg_text(a).unwrap_or_default();
        if !raw.contains('\\') {
            return raw;
        }
        let nodes = self.conv_arg(a);
        crate::tree::plain_text(&nodes)
    }

    pub(crate) fn arg_text(&self, a: Option<&Arg>) -> Option<String> {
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

    pub(crate) fn conv_arg(&mut self, a: Option<&Arg>) -> Vec<Node> {
        let mut out = Vec::new();
        if let Some(ArgValue::Nodes(n)) = a.map(|a| &a.value) {
            let n = n.clone();
            self.list(&n, &mut out);
        }
        out
    }

    pub(crate) fn warn_once(&mut self, key: &str, span: Span, msg: String) {
        if self.warned.insert(key.to_string()) {
            self.sink
                .emit(Diagnostic::new(codes::DOC_UNSUPPORTED, msg).with_primary(span, "here"));
        }
    }

    pub(crate) fn new_anchor(&mut self) -> String {
        self.anchors += 1;
        format!("@a{}", self.anchors)
    }

    /// `\refstepcounter`: steps and makes the counter the label target.
    pub(crate) fn refstep(&mut self, counter: &str, name: String) -> String {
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

    /// The body of a float of `kind` (its captions numbered in the float's counter).
    pub(crate) fn float_body(&mut self, kind: FloatKind, e: &Environment) -> Vec<Node> {
        self.float_body_with(kind, e, Builder::list)
    }

    /// [`Self::float_body`] with the body converted by `conv` (algorithm2e's lines).
    pub(crate) fn float_body_with(
        &mut self,
        kind: FloatKind,
        e: &Environment,
        conv: impl FnOnce(&mut Self, &[NodeId], &mut Vec<Node>),
    ) -> Vec<Node> {
        let saved = (
            self.in_float.replace(kind),
            std::mem::take(&mut self.float_pending_labels),
            std::mem::replace(&mut self.float_has_caption, false),
        );
        // subfigure letters restart in every float (SPEC §5.4)
        let saved_sub = std::mem::replace(&mut self.sub_counter, 0);
        let saved_mc = std::mem::replace(&mut self.pkg.boxes.main_caption, false);
        let mut body = Vec::new();
        conv(self, &e.body, &mut body);
        self.sub_counter = saved_sub;
        self.pkg.boxes.main_caption = saved_mc;
        for (key, _) in std::mem::take(&mut self.float_pending_labels) {
            self.bind_label(&key);
        }
        self.in_float = saved.0;
        self.float_pending_labels = saved.1;
        self.float_has_caption = saved.2;
        body
    }

    /// `\def\@currentlabel{value}`: a following `\label` refers to `value` (of
    /// `counter`), at the anchor of the last `\refstepcounter`.
    pub(crate) fn set_current_label(&mut self, value: String, counter: &str) {
        let anchor = self
            .cur
            .as_ref()
            .map(|c| c.anchor.clone())
            .unwrap_or_default();
        self.cur = Some(CurLabel {
            value,
            counter: counter.to_string(),
            name: String::new(),
            anchor,
        });
    }

    pub(crate) fn bind_label(&mut self, key: &str) {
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

    /// `\label{key}` (SPEC §5.5): binds `key` now, or at the float's caption when the
    /// label comes first inside a float (D-004).
    pub(crate) fn label_node(&mut self, key: &str, span: Span) -> Node {
        if self.in_float.is_some() && !self.float_has_caption {
            self.float_pending_labels.push((key.to_string(), span));
        } else {
            self.bind_label(key);
        }
        Node::Label(key.to_string())
    }

    /// A footnote with content `body` and the next mark (`packages::api::footnote`).
    pub(crate) fn footnote_node(&mut self, mark: Option<String>, body: Vec<Node>) -> Node {
        let (ctr, mp) = self.footnote_counter();
        let mark = mark.unwrap_or_else(|| {
            self.counters.step(ctr);
            self.counters.the(ctr)
        });
        Node::Footnote {
            mark,
            body,
            minipage: mp,
        }
    }

    /// `footnote`, or `mpfootnote` inside a minipage (and whether it is that).
    fn footnote_counter(&self) -> (&'static str, bool) {
        if self.in_minipage > 0 {
            ("mpfootnote", true)
        } else {
            ("footnote", false)
        }
    }

    /// `\footnote[mark]{body}`: an explicit numeric mark is not counted; the body is
    /// not a label target (SPEC §5.4).
    fn footnote_with(&mut self, mark_arg: Option<String>, body: Option<&Arg>) -> Node {
        let (ctr, mp) = self.footnote_counter();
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
        let body = self.conv_arg(body);
        self.cur = saved;
        self.footnote_node(Some(mark), body)
    }

    /// The citation node of a `\cite`-like command (SPEC §7.1): braced arguments are
    /// key lists, bracketed ones the pre- and post-notes (one note is the post-note).
    pub(crate) fn cite_node(&mut self, name: &str, c: &Command) -> Node {
        let mut keys = Vec::new();
        let mut opts = Vec::new();
        for arg in &c.args {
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
        Node::Cite {
            cmd: name.to_string(),
            keys,
            notes: Box::new(notes),
        }
    }

    pub(crate) fn begin_document(&mut self) {
        self.pkg.boxes.in_body = true;
        // class-dependent counters were set at \documentclass
        self.language.clone_from(&self.settings.language);
        self.settings
            .start_page_style
            .clone_from(&self.settings.page_style);
    }

    // ------------------------------------------------------------ list walking

    pub(crate) fn list(&mut self, ids: &[NodeId], out: &mut Vec<Node>) {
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
            if matches!(self.ast.command_name(id), Some("tikz" | "tikzstyle")) {
                i = self.tikz_inline(ids, i, out);
                continue;
            }
            if self.ast.command_name(id) == Some("xspace") {
                if xspace_wants_space(self.ast, ids.get(i + 1).copied()) {
                    out.push(Node::Space);
                }
                i += 1;
                continue;
            }
            // `\begingroup..\endgroup` in one list is a group like `{..}`: the size,
            // font and lengths set in it end with it (SPEC §5.3)
            if self.ast.command_name(id) == Some("begingroup") {
                if let Some(j) = matching_endgroup(self.ast, ids, i) {
                    self.format_undo.push(Vec::new());
                    self.noclear_groups.push(false);
                    let mut inner = Vec::new();
                    self.list(&ids[i + 1..j], &mut inner);
                    self.end_format_group();
                    let noclear = self.noclear_groups.pop() == Some(true);
                    out.push(Node::Group(inner));
                    if noclear {
                        out.push(Node::SetLength {
                            name: "#noclear".into(),
                            value: LengthExpr("0sp".into()),
                            add: false,
                        });
                    }
                    i = j + 1;
                    continue;
                }
            }
            // `\char<number>`: the slot of the current font (SPEC §5.3)
            if self.ast.command_name(id) == Some("char") {
                if let Some((code, j)) = char_code(self.ast, ids, i + 1) {
                    let c = crate::encoding::raw_slot(code);
                    self.push_text(out, &c.to_string());
                    i = j;
                    continue;
                }
            }
            // `\penalty<number>` (a `.bbl`'s `51\penalty0 (3)`): the penalty, and the text
            // after the number's digits stays text (SPEC §4.5)
            if self.ast.command_name(id) == Some("penalty") {
                if let Some((p, rest, j)) = penalty_value(self.ast, ids, i + 1) {
                    out.push(Node::Penalty(p));
                    if let Some(r) = rest {
                        self.push_text(out, &r);
                    }
                    i = j;
                    continue;
                }
            }
            // box registers: `\setbox\r=\vbox{..}` stores, `\unvbox\r` sets (SPEC §5.2)
            match self.ast.command_name(id) {
                Some("setbox") => {
                    if let Some(j) = self.setbox(ids, i) {
                        i = j;
                        continue;
                    }
                }
                Some("box" | "unvbox" | "unhbox" | "copy" | "unhcopy" | "unvcopy" | "usebox") => {
                    if let Some(j) = self.use_box(ids, i, out) {
                        i = j;
                        continue;
                    }
                }
                _ => {}
            }
            // TeX register syntax: `\count255=0`, `\parindent=0pt`, `\tolerance 1000`
            if let Some(name) = self.ast.command_name(id) {
                if is_register(name) {
                    let name = name.to_string();
                    let mut j = i + 1;
                    let mut value = String::new();
                    // the text after an integer's digits (`\tolerance\@M Hello`: the
                    // constant's digits and `Hello` are adjacent text)
                    let mut rest = None;
                    let int = !is_length_register(&name)
                        && !matches!(name.as_str(), "count" | "dimen" | "skip" | "toks");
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
                                if int {
                                    // an integer is `[=][+-]digits`: the rest is text
                                    let n = t
                                        .char_indices()
                                        .find(|&(k, c)| {
                                            !(c.is_ascii_digit()
                                                || (k == 0 && c == '=' && value.is_empty())
                                                || (matches!(c, '+' | '-')
                                                    && !value
                                                        .contains(|d: char| d.is_ascii_digit())
                                                    && !t[..k]
                                                        .contains(|d: char| d.is_ascii_digit())))
                                        })
                                        .map_or(t.len(), |(k, _)| k);
                                    if n < t.len() {
                                        if n == 0 {
                                            break;
                                        }
                                        value.push_str(&t[..n]);
                                        rest = Some(t[n..].to_string());
                                        j += 1;
                                        break;
                                    }
                                }
                                value.push_str(t);
                            }
                            // a kernel constant (`\tolerance\@M`, `\savingvdiscards=\@ne`)
                            NodeKind::Command(c) if value.is_empty() || value == "=" => {
                                if let Some(v) = register_constant(
                                    self.ast.str(c.name),
                                    is_length_register(&name),
                                ) {
                                    value.push_str(v);
                                    j += 1;
                                }
                                break;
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
                            if !self.pkg.boxes.in_body {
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
                        if let Some(r) = rest {
                            self.push_text(out, &r);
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

    /// A list of contents, figures or tables as LaTeX reads it at this point: the
    /// current `tocdepth` and title macro (SPEC §5.4).
    pub(crate) fn list_call(&self, list: ListOf) -> Node {
        // the tufte classes' titletoc entries of figures and tables ignore `tocdepth`
        let tufte = self.class.family == ClassFamily::Tufte && list != ListOf::Contents;
        Node::ListOf(crate::tree::ListCall {
            list,
            depth: if tufte {
                1
            } else {
                self.counters.get("tocdepth")
            },
            title: self.settings.names.get(list.name_macro()).cloned(),
            heading: true,
        })
    }

    pub(crate) fn push_text(&mut self, out: &mut Vec<Node>, t: &str) {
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
    pub(crate) fn node(&mut self, id: NodeId, out: &mut Vec<Node>) {
        let ast = self.ast;
        match ast.kind(id) {
            NodeKind::Root(c) => {
                let c = c.clone();
                self.list(&c, out);
            }
            NodeKind::Text(t) => {
                let t = ast.str(*t).to_string();
                // a word after a space, a paragraph break or a heading (SPEC §9.4). Not
                // right after other nodes: stages look at a node's successor (italic
                // correction after `\emph{..}` checks for `.`), nor at the start of a
                // list, whose shape they match on (`[Node::Text(..)]`)
                if self.opts.sync
                    && matches!(
                        out.last(),
                        Some(Node::Space | Node::ParBreak | Node::Heading(_))
                    )
                {
                    if let Some(off) = self.sync_offset(id) {
                        out.push(Node::Sync(off));
                    }
                }
                self.push_text(out, &t);
            }
            NodeKind::Space => out.push(Node::Space),
            NodeKind::ParBreak => out.push(Node::ParBreak),
            NodeKind::Tilde => out.push(Node::Tie),
            NodeKind::Let(l) => {
                let target = match l.target {
                    folio_syntax::ast::LetTarget::Command(t) => Some(ast.str(t)),
                    folio_syntax::ast::LetTarget::Char(_) => None,
                };
                self.note_let(ast.str(l.name), target, ast.span(id));
                if let folio_syntax::ast::LetTarget::Command(t) = l.target {
                    let (n, t) = (ast.str(l.name), ast.str(t));
                    if !n.starts_with("end") && is_known_env(t) {
                        // `\let\oldX=\X` (and `\let\endoldX=\endX`): `\begin{oldX}`
                        // is the environment `X` (a wrapper renewing `X` uses it)
                        self.env_aliases.insert(n.to_string(), t.to_string());
                    }
                }
                if ast.str(l.name) == "addcontentsline" {
                    // `\let\addcontentsline\@gobblethree` turns the entries off, a `\let` to
                    // any other macro (one that writes them) back on
                    self.toc_off = matches!(l.target, folio_syntax::ast::LetTarget::Command(t)
                        if ast.str(t).contains("gobble") || ast.str(t) == "relax");
                }
                if matches!(ast.str(l.name), "clearpage" | "cleardoublepage") {
                    // `\let\clearpage\relax` in a group: the chapter heads and lists in it
                    // start no new page (SPEC §5.7); local, as a length of the group
                    let off = matches!(l.target, folio_syntax::ast::LetTarget::Command(t)
                        if ast.str(t) == "relax" || ast.str(t) == "empty");
                    if let Some(g) = self.noclear_groups.last_mut() {
                        *g = true;
                    }
                    out.push(Node::SetLength {
                        name: "#noclear".into(),
                        value: LengthExpr(if off { "1sp" } else { "0sp" }.into()),
                        add: false,
                    });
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
                // caption's `\captionsetup{type=figure}` makes the group a float of
                // that type for `\caption` until the group ends
                let in_float = self.in_float;
                self.list(&c, &mut inner);
                self.in_float = in_float;
                self.end_format_group();
                out.push(Node::Group(inner));
            }
            NodeKind::Math(m) => {
                self.beamer_scan_math(&m.body);
                if m.delim.is_display() {
                    out.push(Node::DisplayMath(Box::new(MathEnv {
                        name: if m.delim == MathDelim::DoubleDollar {
                            "$$".into()
                        } else {
                            "\\[".into()
                        },
                        body: m.body.clone(),
                        numbers: vec![None],
                        align: false,
                    })));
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
                let in_float = self.in_float;
                self.environment(id, &e, out);
                self.in_float = in_float;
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
                if d.effective {
                    let name = self.s(d.name).to_string();
                    let env = d.form.is_environment();
                    self.note_definition(&name, &d.body, ast.span(id), env);
                }
                self.definition(&d);
                // \renewcommand{\arraystretch}{f} is scoped like a length (SPEC §5.1)
                if self.s(d.name) == "arraystretch" {
                    let v = self.src(&d.body).trim().to_string();
                    if crate::keyval::parse_factor(&v).is_some() {
                        let value = LengthExpr(format!("{v}pt"));
                        if !self.pkg.boxes.in_body {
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

    pub(crate) fn definition(&mut self, d: &folio_syntax::ast::Definition) {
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
        if name == "baselinestretch" && !self.format_undo.is_empty() {
            // local to its group (`{\renewcommand\baselinestretch{.9}\textsc{..}}` in a
            // title block); the stretch is document-wide here, so it ends with the group
            let old = self.settings.names.get(&name).cloned();
            self.stretch_undo.push((self.format_undo.len(), old));
        }
        self.settings.names.insert(name, val);
    }

    /// Restores the `\thex` templates redefined in the group that ends.
    pub(crate) fn end_format_group(&mut self) {
        if let Some(frame) = self.format_undo.pop() {
            for (name, fmt) in frame.into_iter().rev() {
                self.counters.set_format(&name, fmt);
            }
        }
        while self
            .kernel_undo
            .last()
            .is_some_and(|(d, _)| *d > self.format_undo.len())
        {
            if let Some((_, k)) = self.kernel_undo.pop() {
                self.settings.kernel = k;
            }
        }
        while self
            .stretch_undo
            .last()
            .is_some_and(|(d, _)| *d > self.format_undo.len())
        {
            if let Some((_, old)) = self.stretch_undo.pop() {
                match old {
                    Some(v) => self.settings.names.insert("baselinestretch".into(), v),
                    None => self.settings.names.remove("baselinestretch"),
                };
            }
        }
    }

    /// Parses a `\thex` body into a template.
    pub(crate) fn format_template(&self, body: &[NodeId]) -> Vec<FmtPart> {
        let mut out = Vec::new();
        let mut pending: Option<NumStyle> = None;
        for &id in body {
            if let (Some(st), NodeKind::Command(c)) = (pending, self.ast.kind(id)) {
                if let Some(ctr) = self.s(c.name).strip_prefix("c@") {
                    out.push(FmtPart::Num(st, ctr.to_string()));
                    pending = None;
                    continue;
                }
            }
            pending = None;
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
                    } else if let Some(st) = n.strip_prefix('@').and_then(NumStyle::from_command) {
                        // `\@fnsymbol\c@footnote`, `\@arabic\c@x`: the kernel's forms
                        // of `\fnsymbol{footnote}` (SPEC §5.8 "Redefinitions")
                        match self.arg_text(c.args.first()) {
                            Some(a) => {
                                let ctr = a.trim().trim_start_matches("\\c@").to_string();
                                out.push(FmtPart::Num(st, ctr));
                            }
                            None => pending = Some(st),
                        }
                    }
                }
                NodeKind::Group(g) => out.extend(self.format_template(g)),
                _ => {}
            }
        }
        out
    }

    pub(crate) fn assignment(&mut self, a: &folio_syntax::ast::Assignment, out: &mut Vec<Node>) {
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
                if !self.pkg.boxes.in_body {
                    self.settings.lengths.push((name, value, add));
                }
            }
            AssignOp::SetToWidth | AssignOp::SetToHeight | AssignOp::SetToDepth => {}
        }
    }

    /// Evaluates an integer expression: a literal, `\value{c}`, or `\thec`.
    pub(crate) fn eval_int(&self, s: &str) -> Option<i64> {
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
    pub(crate) fn command(&mut self, id: NodeId, c: &Command, out: &mut Vec<Node>) {
        let name = self.s(c.name).to_string();
        let span = self.ast.span(id);
        let args = &c.args;
        let a = |i: usize| args.get(i);
        // package and class modules (ADR-0008): catch-all hooks, then by name
        let d = packages::dispatch();
        let call = Call {
            id,
            name: &name,
            cmd: c,
            span,
        };
        if d.any_command.iter().any(|f| f(self, &call, out)) {
            return;
        }
        if self.bib_command(id, &name, c, out) {
            return;
        }
        if bib::is_cite_command(&name) {
            self.record_cites(c);
        }
        if d.commands(&name).iter().any(|f| f(self, &call, out)) {
            return;
        }
        // font commands
        if let Some(decl) = text_font_command(&name) {
            let mut inner = vec![Node::Font(decl)];
            let body = self.conv_arg(a(0));
            // `\text@command`: an empty or blank argument has no corrections; otherwise
            // `\check@icl` (in the new font, unless the argument starts with `.` or `,`,
            // `\nocorrlist`) and `\check@icr` (after the group, in the outer font; a
            // following `.` or `,` drops it): the italic correction of the last character
            // when the font is upright (`a \textbf{b}`: `a`'s, before the space;
            // `\textbf{if}`: 1.09pt)
            let blank = body.iter().all(|n| match n {
                Node::Space => true,
                Node::Text(t) => t.trim().is_empty(),
                _ => false,
            });
            let nocorr = matches!(body.first(), Some(Node::Text(t)) if t.starts_with(['.', ',']));
            if !blank && !nocorr {
                inner.push(Node::MaybeIc);
            }
            inner.extend(body);
            out.push(Node::Group(inner));
            if !blank {
                out.push(Node::MaybeIc);
            }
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
        // `\arabic{c}`, `\alph{c}`, `\Roman{c}`, .. in running text: the counter's value
        // now (SPEC §5.5)
        if let Some(st) = NumStyle::from_command(&name) {
            let ctr = self.arg_text(c.args.first()).unwrap_or_default();
            let ctr = ctr.trim();
            if self.counters.exists(ctr) && ctr != "page" {
                let v = st.format(self.counters.get(ctr));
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
                // a braced value keeps its commas (`font={small,it}`): read the source
                let src = self.arg_src(a(0)).unwrap_or_default();
                let opts = if src.contains('{') {
                    src
                } else {
                    self.arg_text(a(0)).unwrap_or_default()
                };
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
            "title" => {
                let saved = std::mem::replace(&mut self.in_title_arg, true);
                self.title.title = Some(self.conv_arg(a(1)));
                self.in_title_arg = saved;
            }
            // ---- ICML's style (SPEC §5.7)
            // ---- native class modules (SPEC §5.7): title-block data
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
                let saved = std::mem::replace(&mut self.in_title_arg, true);
                self.title.authors = authors
                    .into_iter()
                    .map(|ids| {
                        let mut o = Vec::new();
                        self.list(&ids, &mut o);
                        o
                    })
                    .collect();
                self.in_title_arg = saved;
            }
            "date" => self.title.date = Some(self.conv_arg(a(0))),
            "thanks" => {
                let t = self.conv_arg(a(0));
                if self.in_title_arg
                    && self.settings.class_style.title == crate::classes::TitleKind::Article
                    && self.class.name != "amsart"
                    && self.settings.class_style.module.is_none()
                {
                    // the standard classes: a footnote marked \fnsymbol (*, †, ..) where
                    // the \thanks stands, in the author line (SPEC §5.7)
                    self.title.thanks.push(Vec::new());
                    let n = self.title.thanks.len();
                    out.push(Node::Footnote {
                        mark: fnsymbol(n),
                        body: t,
                        minipage: false,
                    });
                } else {
                    self.title.thanks.push(t);
                    if self.in_title_arg
                        && self.settings.class_style.title == crate::classes::TitleKind::Ieee
                    {
                        // `IEEEtran`'s author `\halign`: a `\thanks` after a block's
                        // `\crcr` starts a row (SPEC §5.7); its place is kept
                        out.push(Node::Group(Vec::new()));
                    }
                }
            }
            "maketitle" => {
                out.push(Node::TitleBlock(Box::new(self.title.clone())));
                if self.settings.class_style.title == crate::classes::TitleKind::Ieee {
                    // IEEEtran: the \thanks are unmarked notes at the foot of the page
                    for t in self.title.thanks.iter().filter(|t| !t.is_empty()) {
                        out.push(Node::Footnote {
                            mark: String::new(),
                            body: t.clone(),
                            minipage: false,
                        });
                    }
                }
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
            // amsthm: \newtheoremstyle{name}{above}{below}{body font}{indent}{head font}
            // {punct}{head space}{head spec} (SPEC §5.8)
            "newtheoremstyle" => {
                let src = |i: usize| self.arg_src(a(i)).unwrap_or_default().trim().to_string();
                let n = self.arg_text(a(0)).unwrap_or_default();
                let style = crate::tree::ThmStyle {
                    above: src(1),
                    below: src(2),
                    body_font: parse_font_decls(&src(3)),
                    indent: src(4),
                    head_font: parse_font_decls(&src(5)),
                    punct: self.arg_text(a(6)).unwrap_or_default(),
                    head_sep: src(7),
                };
                if !n.trim().is_empty() {
                    self.thm_styles.insert(n.trim().to_string(), style);
                }
            }
            // a differing definition of a local copy of a native class (SPEC §5.8,
            // `packages/localcopy.rs`)
            "FolioNotFollowed" => {
                if let Some(n) = self.arg_text(a(0)) {
                    if let Some((file, what)) = n.split_once(": ") {
                        // a local copy that is another version of the file
                        self.sink.emit(
                            Diagnostic::new(
                                codes::DOC_REDEF_NOT_FOLLOWED,
                                format!(
                                    "the local copy of `{file}` ({what}) is another version of \
                                     the file: its definitions are not followed"
                                ),
                            )
                            .with_primary(span, "loaded here")
                            .with_note("folio implements the distributed file natively (SPEC §5.8 \"Local copies of native classes\")"),
                        );
                    } else {
                        self.note_not_followed(n.trim().trim_start_matches('\\'), span);
                    }
                }
            }
            "numberwithin" | "counterwithin" | "@addtoreset" => {
                let (x, p) = (
                    self.arg_text(a(a_off(args))),
                    self.arg_text(a(a_off(args) + 1)),
                );
                // `\@addtoreset` and `\counterwithin*` only reset the counter with
                // its parent; `\thex` stays (SPEC §5.6)
                let reset_only = name == "@addtoreset"
                    || args.first().is_some_and(|a| matches!(a.shape, ArgShape::Star));
                if let (Some(x), Some(p)) = (x, p) {
                    if reset_only {
                        self.counters.reset_with(&x, &p);
                    } else {
                        self.counters.within(&x, &p);
                    }
                }
            }
            "pagestyle" => {
                let st = self.arg_text(a(0)).unwrap_or_default();
                // fancyhdr's old interface: `fancyplain` is `fancy` (SPEC §6.4)
                let st = if st == "fancyplain" { "fancy".into() } else { st };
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
            // a preamble \urlstyle is the document's (url.sty, SPEC §5.8)
            "urlstyle" if !self.pkg.boxes.in_body => {
                if let Some(v) = self.arg_text(a(0)) {
                    self.settings.names.insert("@urlstyle".into(), v.trim().to_string());
                }
            }
            "frenchspacing" => self.settings.french_spacing = true,
            "nonfrenchspacing" => self.settings.french_spacing = false,
            "flushbottom" => self.settings.flush_bottom = Some(true),
            "raggedbottom" => self.settings.flush_bottom = Some(false),
            // \fontsize{10}{12pt}(\selectfont); LaTeX 2.09's \@setsize\normalsize{12pt}\xpt\@xpt
            "fontsize" | "@setsize" => {
                let (sz, skip) = if name == "fontsize" {
                    (a(0), a(1))
                } else {
                    (a(3), a(1))
                };
                let dim = |b: &Self, x: Option<&folio_syntax::ast::Arg>| -> Option<i32> {
                    let v = replace_constants(&b.arg_src(x)?);
                    let v = v.trim();
                    let v = if v.ends_with(|c: char| c.is_ascii_digit() || c == '.') {
                        format!("{v}pt")
                    } else {
                        v.to_string()
                    };
                    folio_layout::Scaled::parse(&v).map(|s| s.0)
                };
                if let (Some(size), Some(skip)) = (dim(self, sz), dim(self, skip)) {
                    out.push(Node::Font(FontDecl::Exact { size, skip }));
                }
            }
            "today" => {
                let t = today(&self.language, self.opts.today);
                self.push_text(out, &t);
            }
            // the name strings used in text (`\textbf{\abstractname}` in a style's
            // own abstract; SPEC §5.7)
            "contentsname" | "listfigurename" | "listtablename" | "figurename" | "tablename"
            | "abstractname" | "refname" | "bibname" | "indexname" | "chaptername"
            | "appendixname" | "partname" | "proofname" => {
                let t = self.name(&name);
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
            "tableofcontents" => out.push(self.list_call(ListOf::Contents)),
            "listoffigures" => out.push(self.list_call(ListOf::Figures)),
            "listoftables" => out.push(self.list_call(ListOf::Tables)),
            // tocloft's `\newlistof{listings}{lol}{..}` defines `\listoflistings` over the
            // same `.lol` entries (cleanthesis's `\lstlistoflistings`)
            "lstlistoflistings" | "listoflistings" => out.push(self.list_call(ListOf::Listings)),
            // a class's `\tableofcontents` over `\@starttoc{toc}`: the list without its
            // heading (SPEC §5.8 "Redefinitions")
            "@starttoc" => {
                let list = match self.arg_text(a(0)).as_deref().map(str::trim) {
                    Some("lof") => Some(ListOf::Figures),
                    Some("lot") => Some(ListOf::Tables),
                    Some("toc") => Some(ListOf::Contents),
                    _ => None,
                };
                if let Some(l) = list {
                    let mut call = self.list_call(l);
                    if let Node::ListOf(c) = &mut call {
                        c.heading = false;
                    }
                    out.push(call);
                }
            }
            "addcontentsline" => {
                let list = match self.arg_text(a(0)).as_deref() {
                    Some("lof") => ListOf::Figures,
                    Some("lot") => ListOf::Tables,
                    Some("lol") => ListOf::Listings,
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
                let n = self.label_node(&key, span);
                out.push(n);
            }
            // cleveref's `\cref`, `\Cref`, ...: packages/cleveref.rs
            "ref" | "pageref" | "eqref" | "autoref" | "nameref" | "Autoref" | "vref" => {
                let kind = match name.as_str() {
                    "pageref" => RefKind::PageRef,
                    "eqref" => RefKind::EqRef,
                    "autoref" | "Autoref" => RefKind::AutoRef,
                    "nameref" => RefKind::NameRef,
                    _ => RefKind::Ref,
                };
                self.settings.page_reads |= kind == RefKind::PageRef;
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
                let n = self.footnote_with(mark_arg, a(1));
                out.push(n);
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
            "caption" => {
                if self.beamer_caption(c, out) {
                } else if self.in_float.is_none() {
                    // LaTeX: "\caption outside float"; the kernel's recovery gobbles
                    // \@caption, so the text is set as ordinary text, without a label or a
                    // number; caption.sty's (`\caption@withoptargs\@gobbletwo`) drops it
                    let gobbled = self.settings.packages.contains_key("caption");
                    self.sink.emit(
                        Diagnostic::new(codes::DOC_CAPTION_OUTSIDE, "`\\caption` outside a float")
                            .with_primary(span, if gobbled { "dropped" } else { "set as text" }),
                    );
                    if !gobbled {
                        let text = self.conv_arg(args.last());
                        out.push(Node::Group(text));
                    }
                } else {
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
            // natbib's `\citet`, `\citep`, ...: packages/natbib.rs
            "cite" | "textcite" | "parencite" | "autocite" | "fullcite" | "citen" | "citeonline"
            | "nocite" => {
                if name == "nocite" {
                    return;
                }
                let n = self.cite_node(&name, c);
                out.push(n);
            }
            // ---- spacing and breaking
            "\\" | "newline" | "tabularnewline" | "linebreak" => {
                if name == "linebreak" {
                    // `\penalty-\@getpen{n}`: 0, \@lowpenalty 51, \@medpenalty 151,
                    // \@highpenalty 301, else (and without `[n]`) \@M (SPEC §5.1)
                    let n = self.arg_text(a(0)).and_then(|t| t.trim().parse::<i32>().ok());
                    let p = match n {
                        Some(0) => 0,
                        Some(1) => -51,
                        Some(2) => -151,
                        Some(3) => -301,
                        _ => -10_000,
                    };
                    out.push(Node::Penalty(p));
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
                if !self.pkg.boxes.in_body {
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
            "leavevmode" => out.push(Node::LeaveVMode),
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
            "smallbreak" | "medbreak" | "bigbreak" => {
                let (penalty, len) = match name.as_str() {
                    "smallbreak" => (-50, "\\smallskipamount"),
                    "medbreak" => (-100, "\\medskipamount"),
                    _ => (-200, "\\bigskipamount"),
                };
                out.push(Node::ParBreak);
                out.push(Node::SkipBreak {
                    penalty,
                    len: LengthExpr(len.into()),
                });
            }
            // `\goodbreak`: `\par\penalty-500`; `\filbreak`: `\par\vfil\penalty-200\vfilneg`
            "goodbreak" => {
                out.push(Node::ParBreak);
                out.push(Node::PageBreak(-500));
            }
            "filbreak" => {
                out.push(Node::ParBreak);
                out.push(Node::VSkip {
                    len: LengthExpr("0pt plus 1fil".into()),
                    add: false,
                });
                out.push(Node::PageBreak(-200));
                out.push(Node::VSkip {
                    len: LengthExpr("0pt plus -1fil".into()),
                    add: false,
                });
            }
            "hfill" => out.push(Node::HFill(2)),
            "hfil" => out.push(Node::HFill(1)),
            "hss" => out.push(Node::HFill(3)),
            "dotfill" | "hrulefill" => out.push(Node::HFill(2)),
            "vfill" | "vfil" => out.push(Node::VFill),
            // `\pagebreak[n]`, n < 4: a page-break penalty, `-\@lowpenalty` .. (SPEC §6.3)
            "pagebreak" if matches!(self.arg_text(a(0)).as_deref().map(str::trim), Some("0" | "1" | "2" | "3")) => {
                let n = self.arg_text(a(0)).unwrap_or_default();
                let p = match n.trim() {
                    "1" => -51,
                    "2" => -151,
                    "3" => -301,
                    _ => 0,
                };
                out.push(Node::PageBreak(p));
            }
            "newpage" | "pagebreak" => out.push(Node::NewPage),
            "clearpage" => out.push(Node::ClearPage { double: false }),
            "cleardoublepage" => out.push(Node::ClearPage { double: true }),
            // `\linespread{f}` and setspace's `\setstretch{f}` in the preamble (or in
            // package code): `\baselinestretch` (SPEC §6.1)
            "linespread" | "setstretch" => {
                if let Some(v) = self.arg_text(a(0)) {
                    if !self.pkg.boxes.in_body {
                        self.settings
                            .names
                            .insert("baselinestretch".into(), v.trim().to_string());
                    }
                }
            }
            // `\symbol{n}` = `\char n` (SPEC §5.3)
            "symbol" => {
                let t = self.arg_text(a(0)).unwrap_or_default();
                let t = t.trim();
                let code = match t.as_bytes().first() {
                    Some(b'\'') => u32::from_str_radix(&t[1..], 8).ok(),
                    Some(b'"') => u32::from_str_radix(&t[1..], 16).ok(),
                    Some(b'`') => t[1..].trim_start_matches('\\').chars().next().map(u32::from),
                    _ => t.parse().ok(),
                };
                if let Some(n) = code {
                    let c = crate::encoding::raw_slot(n);
                    self.push_text(out, &c.to_string());
                }
            }
            "twocolumn" => {
                let top = match a(0).map(|x| &x.value) {
                    Some(ArgValue::Nodes(_)) => self.conv_arg(a(0)),
                    _ => Vec::new(),
                };
                out.push(Node::Columns { n: 2, top });
            }
            // revtex (ltxgrid): no new page (SPEC §6.3 item 5)
            "onecolumngrid" | "twocolumngrid"
                if self.settings.class_style.module == Some("revtex4-2") =>
            {
                out.push(Node::ColumnGrid(if name == "onecolumngrid" { 1 } else { 2 }));
            }
            "onecolumn" => out.push(Node::Columns {
                n: 1,
                top: Vec::new(),
            }),
            "centering" | "center" => out.push(Node::Par(ParDecl::Centering)),
            "raggedright" | "flushleft" => out.push(Node::Par(ParDecl::RaggedRight)),
            "raggedleft" | "flushright" => out.push(Node::Par(ParDecl::RaggedLeft)),
            "endcenter" | "endflushleft" | "endflushright" | "extracolsep" => {}
            "markboth" => {
                let l = self.mark_text(a(0));
                let r = self.mark_text(a(1));
                out.push(Node::Mark {
                    left: Some(l),
                    right: r,
                });
            }
            "markright" => {
                let r = self.mark_text(a(0));
                out.push(Node::Mark {
                    left: None,
                    right: r,
                });
            }
            // ---- boxes
            "mbox" | "hbox" | "text" => {
                let body = self.conv_arg(a(0));
                // \hbox to <dim>{..} (`@boxspec`): the content's own glue fills the width
                let width = (name == "hbox")
                    .then(|| self.arg_src(a(1)))
                    .flatten()
                    .and_then(|s| s.strip_prefix("to ").map(|w| LengthExpr(w.trim().into())));
                let pos = if width.is_some() { 's' } else { 'c' };
                let kind = if name == "hbox" {
                    BoxKind::HBox { width }
                } else {
                    BoxKind::Make { width, pos }
                };
                out.push(Node::Box { kind, body });
            }
            // `\rlap{..}`/`\llap{..}`: `\hbox to\z@{..\hss}`/`\hbox to\z@{\hss..}` (SPEC §5.7)
            "rlap" | "llap" => {
                let body = self.conv_arg(a(0));
                out.push(Node::Box {
                    kind: BoxKind::Make {
                        width: Some(LengthExpr("0pt".into())),
                        pos: if name == "rlap" { 'l' } else { 'r' },
                    },
                    body,
                });
            }
            "makebox" | "framebox" => {
                // `\makebox(w,h)[pos]{..}` is picture mode's (packages/picture); outside a
                // picture its width is `w\unitlength`
                let width = match self.arg_src(a(0)) {
                    Some(p) if !p.is_empty() => {
                        let w = p.split(',').next().unwrap_or("0").trim().to_string();
                        Some(LengthExpr(format!("{w}\\unitlength")))
                    }
                    _ => self.arg_src(a(1)).filter(|s| !s.is_empty()).map(LengthExpr),
                };
                let pos = self
                    .arg_text(a(2))
                    .and_then(|s| s.chars().next())
                    .unwrap_or('c');
                let body = self.conv_arg(a(3));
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
            "begingroup" => {
                self.format_undo.push(Vec::new());
                self.noclear_groups.push(false);
            }
            "endgroup" => {
                self.end_format_group();
                // `\let\clearpage\relax` ends with its `\begingroup`
                if self.noclear_groups.pop() == Some(true) {
                    out.push(Node::SetLength {
                        name: "#noclear".into(),
                        value: LengthExpr("0sp".into()),
                        add: false,
                    });
                }
            }
            "enlargethispage" => {
                let len = self.arg_src(a(1)).unwrap_or_default();
                out.push(Node::EnlargePage(LengthExpr(len)));
            }
            "vbox" | "vtop" => {
                let body = self.conv_arg(a(0));
                out.push(Node::Box {
                    kind: BoxKind::VBox {
                        top: name == "vtop",
                        to: self
                            .arg_src(a(1))
                            .and_then(|s| s.strip_prefix("to ").map(|w| LengthExpr(w.trim().into()))),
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
                let raise = self
                    .arg_src(a(0))
                    .filter(|s| !s.is_empty())
                    .map(|s| Box::new(LengthExpr(s)));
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
            "hyphenation" => {
                // TeX's hyphenation exceptions (SPEC §6.2), for the typesetter
                if let Some(t) = self.arg_text(a(0)) {
                    self.settings
                        .hyphenation
                        .extend(t.split_whitespace().map(str::to_string));
                }
            }
            "item" => {
                // \item outside a list: render its label
                let body = self.conv_arg(a(0));
                out.extend(body);
            }
            "makeindex"
            | "write"
            | "glossary"
            | "makeglossary"
            | "nofiles"
            | "bibliographystyle"
            | "addbibresource"
            | "pdfbookmark"
            | "currentpdfbookmark"
            | "belowpdfbookmark"
            | "subpdfbookmark"
            | "bookmark"
            | "bookmarksetup"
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
            | "ignorespaces"
            | "unskip"
            | "null"
            | "strut"
            | "typeout"
            | "message"
            // keyval's key setting (`\setkeys{Gin}{width=..}`): no effect, keys not text
            | "setkeys"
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
            "fontseries" | "fontshape" => {
                // NFSS's `\fontseries{b}\fontshape{it}\selectfont` (SPEC §5.2): the
                // declaration takes effect at once (it is followed by `\selectfont`)
                let v = self.arg_text(a(0)).unwrap_or_default();
                let v = v.trim();
                let decl = if name == "fontseries" {
                    match v {
                        "m" | "mc" | "l" | "lc" | "el" | "ul" | "c" => Some(FontDecl::Series(Series::Medium)),
                        "" => None,
                        _ => Some(FontDecl::Series(Series::Bold)),
                    }
                } else {
                    match v {
                        "it" => Some(FontDecl::Shape(Shape::Italic)),
                        "sl" => Some(FontDecl::Shape(Shape::Slanted)),
                        "sc" => Some(FontDecl::Shape(Shape::SmallCaps)),
                        "n" | "up" => Some(FontDecl::Shape(Shape::Upright)),
                        _ => None,
                    }
                };
                out.extend(decl.map(Node::Font));
            }
            "textsuperscript" => {
                let body = self.conv_arg(a(0));
                out.push(Node::Box {
                    kind: BoxKind::Sup,
                    body,
                });
            }
            "underline" | "emph*" | "uline" | "textnormal*" | "NoCaseChange" => {
                let body = self.conv_arg(args.last());
                out.push(Node::Group(body));
            }
            "multicolumn" => {
                let body = self.conv_arg(args.last());
                out.push(Node::Group(body));
            }
            "hline" | "toprule" | "midrule" | "bottomrule" | "cline" | "cmidrule"
            | "addlinespace" | "endhead" | "endfirsthead" | "endfoot" | "endlastfoot"
            | "noalign" | "specialrule" | "morecmidrules" => {}
            "newblock" => {}
            "reversemarginpar" => {
                self.settings
                    .names
                    .insert("@reversemarginpar".into(), String::new());
            }
            "normalmarginpar" => {
                self.settings.names.remove("@reversemarginpar");
            }
            // `\marginpar[left]{text}` (SPEC §5.4)
            "marginpar" => {
                let left = match a(0).map(|x| &x.value) {
                    Some(ArgValue::Nodes(_)) => Some(self.conv_arg(a(0))),
                    _ => None,
                };
                let body = self.conv_arg(args.last());
                self.settings.page_reads |= left.is_some();
                out.push(Node::MarginNote { left, body });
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

    pub(crate) fn document_class(&mut self, c: &Command, span: Span) {
        let opts = self.arg_text(c.args.first()).unwrap_or_default();
        let name = self.arg_text(c.args.get(1)).unwrap_or_default();
        let options: Vec<String> = opts
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let module = crate::classes::lookup(&name, &options);
        let family = crate::packages::bookclass::lookup(&name, &options);
        let base = match name.as_str() {
            "report" | "book" => name.clone(),
            "amsart" | "article" => name.clone(),
            "beamer" => name.clone(),
            // exam: article with its own geometry and question lists (packages/exam.rs)
            "exam" => "article".into(),
            _ if family.is_some() => family.as_ref().map_or("book", |f| f.base).to_string(),
            _ if module.is_some() => name.clone(),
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
            if f.family == ClassFamily::Ams && self.class.has_chapters() {
                // amsbook.cls: `\thesection` is `\arabic{section}`, figures and tables
                // are reset by chapters but print `\arabic` alone, equations run on
                // through the book (SPEC §5.4)
                let arabic = |n: &str| vec![FmtPart::Num(NumStyle::Arabic, n.into())];
                for n in ["section", "figure", "table"] {
                    self.counters.set_format(n, arabic(n));
                }
                self.counters.new_counter("equation", None);
            }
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
            if let Some(t) = crate::packages::bookclass::size_table(&f.family, self.class.size) {
                for (i, (sz, sk)) in t.iter().enumerate() {
                    let a = crate::class::pt(sz).0;
                    let b = crate::class::pt(sk).0;
                    self.settings.size_overrides.insert(i, (a, b));
                }
            }
            for (lvl, st) in crate::packages::bookclass::section_styles(&f.family, f.base) {
                self.settings.section_styles.insert(lvl, st);
            }
            if matches!(f.family, ClassFamily::Koma(_)) {
                // KOMA-Script: `\parindent` 1em
                self.settings
                    .lengths
                    .push(("parindent".into(), LengthExpr("1em".into()), false));
            } else if f.family == ClassFamily::Ams {
                // amsbook 18pt, amsart's \normalparindent 12pt
                let p = if f.base == "amsart" { "12pt" } else { "18pt" };
                self.settings
                    .lengths
                    .push(("parindent".into(), LengthExpr(p.into()), false));
            }
        }
        if let Some(m) = module {
            self.apply_class_module(m, span);
        }
        // acmart's `\AtEndPreamble` link colours, after the packages its module loads
        // (xcolor's colour table, hyperref's `hidelinks`)
        if self.class.name == "acmart" {
            crate::packages::acmart_links(self);
        }
        if self.class.family == ClassFamily::Tufte {
            crate::packages::tufte::class_setup(self, span);
        }
        if name == "exam" {
            for (k, v) in crate::packages::exam::lengths(&self.class.paper) {
                self.settings.lengths.push((k.into(), LengthExpr(v), false));
            }
            self.settings.page_style = "empty".into();
            self.pkg.exam.answers = self.class.options.iter().any(|o| o == "answers");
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

    /// A native class module (SPEC §5.7, `classes.rs`): its data goes into the
    /// channels a class-author `.cls` would use, before the class options the
    /// document gives; its packages are loaded as `\RequirePackage`s.
    pub(crate) fn apply_class_module(&mut self, m: crate::classes::ClassModule, span: Span) {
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
        // a class's list skips are its \@listI; a page-layout package's (ICML's) are
        // global assignments that article's \@listI overrides in lists
        let is_class = crate::classes::CLASSES
            .iter()
            .any(|(n, _)| *n == self.class.name);
        for (k, v) in m.lengths {
            if is_class && matches!(k, "topsep" | "itemsep" | "parsep") {
                // the class's \@listI (first-level lists, SPEC §5.8)
                self.settings
                    .lengths
                    .push((format!("@listI:{k}"), LengthExpr(v.clone()), false));
            }
            self.settings
                .lengths
                .push((k.to_string(), LengthExpr(v), false));
        }
        for (k, v) in m.names {
            if k == "@twoside" {
                self.class.twoside = true;
                continue;
            }
            if k == "@flushbottom" {
                // a class whose `\@textbottom` has (almost) no stretch (acmart's
                // `\vskip\z@\@plus 1pt`): its pages are set as with `\flushbottom`
                self.settings.flush_bottom = Some(true);
                continue;
            }
            self.settings.names.insert(k.to_string(), v.to_string());
        }
        for (lvl, st) in m.sections {
            self.settings.section_styles.insert(lvl, st);
        }
        for (ctr, fmt) in m.formats {
            self.counters.set_format(ctr, fmt);
        }
        if self.class.name == "IEEEtran"
            && !(self.class.options.iter().any(|o| o == "compsoc")
                && self.class.options.iter().any(|o| o == "conference"))
        {
            // IEEEtran numbers \paragraph (`a)`); compsoc conferences stop at 3
            self.counters.set("secnumdepth", 4);
        }
        if let Some(e) = m.encoding {
            self.settings.encoding = e.to_string();
        }
        self.settings.page_style = m.page_style.to_string();
        if m.french_spacing {
            self.settings.french_spacing = true;
        }
        if m.interword.is_some() {
            self.settings.interword = m.interword;
        }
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

    pub(crate) fn load_package(&mut self, name: &str, opts: Vec<String>, span: Span) {
        // the module's load hook (ADR-0008); packages without a module were already
        // reported by the parser (W0003)
        // the packages it loads first (`\RequirePackage`, the manifest's `requires`:
        // tcolorbox loads xcolor, so its colours exist)
        if let Some(spec) = folio_syntax::manifest::lookup(name) {
            for req in spec.requires {
                if spec.kind != folio_syntax::manifest::Kind::Class
                    && !self.settings.packages.contains_key(*req)
                {
                    self.load_package(req, Vec::new(), span);
                }
            }
        }
        let load = Load {
            name,
            options: &opts,
            span,
            first: !self.settings.packages.contains_key(name),
        };
        for f in packages::dispatch().loads(name) {
            f(self, &load);
        }
        // a package loaded again keeps its options and adds new ones (LaTeX loads it
        // once; later options are checked against the first load)
        let e = self.settings.packages.entry(name.to_string()).or_default();
        for o in opts {
            if !e.contains(&o) {
                e.push(o);
            }
        }
    }

    pub(crate) fn heading(&mut self, name: &str, c: &Command, out: &mut Vec<Node>) {
        let star = matches!(c.args.first().map(|x| &x.value), Some(ArgValue::Bool(true)));
        let short = match c.args.get(1).map(|x| &x.value) {
            Some(ArgValue::Nodes(_)) => Some(self.conv_arg(c.args.get(1))),
            _ => None,
        };
        let title = self.conv_arg(c.args.get(2));
        self.heading_of(name, star, !star, short, title, out);
        if self.opts.sync {
            // the title as a whole starts at its first node (SPEC §9.4); not in the
            // contents entry, the mark or the plain title
            let first = c
                .args
                .get(2)
                .and_then(|a| a.nodes())
                .and_then(|n| n.first())
                .and_then(|&n| self.sync_offset(n));
            if let (Some(off), Some(Node::Heading(h))) = (first, out.last_mut()) {
                h.title.insert(0, Node::Sync(off));
            }
        }
    }

    /// The parsed-text byte of a node for `SyncTeX` (SPEC §9.4): the call site of
    /// macro-generated material; `None` for text from another file.
    fn sync_offset(&self, id: NodeId) -> Option<u32> {
        let n = self.ast.node(id);
        let s = n.origin.unwrap_or(n.span);
        (s.file == self.ast.file).then_some(s.start)
    }

    /// A sectioning command at level `name`: numbered unless `star`, in the contents if
    /// `toc` (KOMA-Script's `\addchap` is unnumbered with an entry).
    pub(crate) fn heading_of(
        &mut self,
        name: &str,
        star: bool,
        toc: bool,
        short: Option<Vec<Node>>,
        title: Vec<Node>,
        out: &mut Vec<Node>,
    ) {
        let level = self
            .heading_levels
            .get(name)
            .copied()
            .unwrap_or(match name {
                "part" => -1,
                "chapter" => 0,
                "section" => 1,
                "subsection" => 2,
                "subsubsection" => 3,
                "paragraph" => 4,
                _ => 5,
            });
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
        out.push(Node::Heading(Box::new(crate::tree::Heading {
            level,
            number,
            title,
            mark,
            anchor,
            appendix: self.appendix,
            star,
        })));
    }

    pub(crate) fn caption(&mut self, c: &Command, out: &mut Vec<Node>) {
        let star = matches!(c.args.first().map(|x| &x.value), Some(ArgValue::Bool(true)));
        let (short_i, long_i) = if matches!(c.args.first().map(|x| x.shape), Some(ArgShape::Star)) {
            (1, 2)
        } else {
            (0, 1)
        };
        let kind = self.in_float.unwrap_or(FloatKind::Figure);
        if self.sub_counter > 0 && self.pkg.boxes.in_sub > 0 {
            // a subcaption inside a subfigure
            let sub = crate::counters::NumStyle::Alph.format(i64::from(self.sub_counter));
            let parent = self.parent_float_counter(kind);
            // subcaption: the float's number is the one its own \caption will take
            let num = if self.pkg.boxes.main_caption {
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
            FloatKind::Algorithm => ("algorithm", self.name("ALG@name")),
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
        self.pkg.boxes.main_caption = true;
        let number = self.counters.the(counter);
        // \@caption begins with \par: the anchor goes after the paragraph before it, which
        // loses its trailing space (TeX §1096)
        out.push(Node::ParBreak);
        out.push(Node::Anchor(anchor.clone()));
        let toc_title = short.unwrap_or_else(|| text.clone());
        if matches!(kind, FloatKind::Figure | FloatKind::Table) && !self.toc_off {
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

    /// subcaption's `\caption@ifcaption`: the subcaptions are set above their body
    /// (`\captionsetup[sub]{position=top}`, or a global `position=top`).
    fn sub_caption_top(&self) -> bool {
        self.settings
            .caption
            .iter()
            .rev()
            .find(|(k, key, _)| key == "position" && (k.is_empty() || k == "sub"))
            .is_some_and(|(_, _, v)| matches!(v.trim(), "top" | "above" | "t"))
    }

    pub(crate) fn parent_float_counter(&self, k: FloatKind) -> &'static str {
        match k {
            FloatKind::Table => "table",
            _ => "figure",
        }
    }

    pub(crate) fn flush_pending_labels(&mut self) {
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

    /// Parses makeindex syntax: `sort@display!sub|encap` (`"` quotes the next char), with
    /// the characters of the document's [`IndexStyle`].
    pub(crate) fn index_entry(&mut self, raw: &str, anchor: String) -> crate::tree::IndexEntry {
        let (levels_text, encap) = index_levels(raw, self.opts.index_style);
        let mut levels = Vec::new();
        for (sort, disp) in levels_text {
            let nodes = self.index_nodes(&disp);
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

    pub(crate) fn name(&self, n: &str) -> String {
        self.settings
            .names
            .get(n)
            .cloned()
            .unwrap_or_else(|| default_name(n, &self.class.name).to_string())
    }

    // ------------------------------------------------------------ environments

    #[allow(clippy::too_many_lines)]
    pub(crate) fn environment(&mut self, id: NodeId, e: &Environment, out: &mut Vec<Node>) {
        let name = self.s(e.name).to_string();
        let name = self.env_aliases.get(&name).cloned().unwrap_or(name);
        let span = self.ast.span(id);
        let base = name.trim_end_matches('*');
        let d = packages::dispatch();
        let call = EnvCall {
            id,
            name: &name,
            env: e,
        };
        if d.any_environment.iter().any(|f| f(self, &call, out)) {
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
            // \begin{list}{default label}{declarations} (SPEC §5.7)
            "list" if e.args.len() >= 2 => {
                let label = self.arg_src(e.args.first()).unwrap_or_default();
                let decls = self.arg_src(e.args.get(1)).unwrap_or_default();
                self.list_preset = Some((list_decls(&decls), Some(label)));
                self.list_env(&name, ListKind::Itemize, false, e, out);
                return;
            }
            // `\trivlist`: a list of the current level with no margins and no labels
            // (`\leftmargin\z@`, `\labelwidth\z@`, `\itemindent\z@`; SPEC §5.7)
            "trivlist" => {
                self.list_preset = Some((
                    vec![("leftmargin".into(), "0pt".into())],
                    Some(String::new()),
                ));
                self.list_env(&name, ListKind::Itemize, false, e, out);
                return;
            }
            _ => {}
        }
        if let Some(def) = self.theorems.get(&name).cloned() {
            self.theorem_env(&def, e, out);
            return;
        }
        if d.defined_environment.iter().any(|f| f(self, &call, out))
            || d.environments(&name).iter().any(|f| f(self, &call, out))
        {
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
                let body = self.float_body(kind, e);
                out.push(Node::Float {
                    kind,
                    placement,
                    body,
                    wide: name.ends_with('*'),
                });
            }
            "subfigure" | "subtable" => {
                // subcaption's \subcaption@minipage: without a position the block is
                // bottom-aligned (`[t]` only for `position=top` captions); `B`/`T` are
                // read as `b`/`t` (SPEC §5.8)
                let pos = self
                    .arg_text(e.args.first())
                    .and_then(|s| s.chars().next())
                    .map_or_else(
                        || if self.sub_caption_top() { 't' } else { 'b' },
                        |c| c.to_ascii_lowercase(),
                    );
                let w = self
                    .arg_src(e.args.get(3).or(e.args.last()))
                    .unwrap_or_default();
                self.sub_counter += 1;
                let saved_sub = self.sub_counter;
                self.pkg.boxes.in_sub += 1;
                let mut body = Vec::new();
                self.list(&e.body, &mut body);
                self.pkg.boxes.in_sub -= 1;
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
            "titlepage" => {
                let mut body = Vec::new();
                self.list(&e.body, &mut body);
                out.push(Node::ClearPage { double: false });
                out.push(Node::PageStyle {
                    style: "empty".into(),
                    this_page: true,
                });
                // the environment is a group: `\centering` in it ends with it
                out.push(Node::Group(body));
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
                    custom: None,
                })));
            }
            "verbatim" | "Verbatim" | "minted" | "alltt" => {
                let text = e
                    .body
                    .iter()
                    .find_map(|&b| match self.ast.kind(b) {
                        NodeKind::VerbatimText(t) => Some(self.s(*t).to_string()),
                        _ => None,
                    })
                    .unwrap_or_default();
                out.push(Node::Verbatim {
                    text,
                    listing: false,
                    inline: false,
                });
            }
            "comment" => {}
            "tabular" | "tabular*" | "tabularx" | "longtable" | "array" | "tabulary" => {
                if let Some((mut t, seps)) = self.tabular(&name, e) {
                    // a title's author tabular split at `\and`/`\And`/`\AND`
                    let mut parts = Vec::new();
                    for &(at, k) in seps.iter().rev() {
                        let rest = t.rows.split_off(at.min(t.rows.len()));
                        parts.push((
                            Tabular {
                                rows: rest,
                                caption: None,
                                head_rows: 0,
                                ..t.clone()
                            },
                            k,
                        ));
                    }
                    out.push(Node::Tabular(Box::new(t)));
                    for (t, k) in parts.into_iter().rev() {
                        match k {
                            AuthorSep::And => out.push(Node::HSpace {
                                len: LengthExpr("1em plus .17fil".into()),
                                star: false,
                            }),
                            AuthorSep::Soft | AuthorSep::Hard => {
                                out.push(Node::HFill(1));
                                out.push(Node::Penalty(if k == AuthorSep::Hard {
                                    -10_000
                                } else {
                                    0
                                }));
                                out.push(Node::HFill(1));
                            }
                        }
                        out.push(Node::Tabular(Box::new(t)));
                    }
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
                out.push(Node::DisplayMath(Box::new(m)));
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
                // unknown environment: body in the surrounding mode (§3.3); a declaration
                // used as an environment (`\begin{small}`) applies to its body
                let mut body = Vec::new();
                if let Some(d) = font_declaration(&name)
                    .or_else(|| Size::from_command(&name).map(FontDecl::Size))
                {
                    body.push(Node::Font(d));
                }
                self.list(&e.body, &mut body);
                out.push(Node::Group(body));
            }
        }
    }

    pub(crate) fn theorem_env(&mut self, def: &TheoremDef, e: &Environment, out: &mut Vec<Node>) {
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
        let custom = self
            .thm_styles
            .get(&def.style)
            .cloned()
            .or_else(|| self.theoremfont_plain(&def.style))
            .map(Box::new);
        out.push(Node::Theorem(Box::new(Theorem {
            head,
            note,
            style: def.style.clone(),
            body,
            custom,
        })));
    }

    /// newpxtext's and newtxtext's `theoremfont` option redefine amsthm's `plain` style
    /// (`\newtheoremstyle{plain}{\medskipamount}{\medskipamount}{\thfamily}{}{\bfseries}
    /// {.}{5pt plus 1pt minus 1pt}{}`; SPEC §5.8).
    fn theoremfont_plain(&self, style: &str) -> Option<crate::tree::ThmStyle> {
        if !matches!(style, "plain" | "") || !self.settings.packages.contains_key("amsthm") {
            return None;
        }
        let on = ["newpxtext", "newtxtext"].iter().any(|p| {
            self.settings
                .packages
                .get(*p)
                .is_some_and(|o| o.iter().any(|x| x == "theoremfont"))
        });
        on.then(|| crate::tree::ThmStyle {
            above: "\\medskipamount".into(),
            below: "\\medskipamount".into(),
            body_font: vec![FontDecl::Shape(Shape::Italic)],
            indent: String::new(),
            head_font: vec![FontDecl::Series(Series::Bold)],
            punct: ".".into(),
            head_sep: "5pt plus 1pt minus 1pt".into(),
        })
    }

    // ---------------------------------------------------------------- lists

    pub(crate) fn list_env(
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
        let short_labels = self.settings.packages.contains_key("enumerate")
            || self
                .settings
                .packages
                .get("enumitem")
                .is_some_and(|o| o.iter().any(|x| x == "shortlabels"));
        let preset = self.list_preset.take();
        let mut label_tpl: Option<String> = None;
        let args: &[folio_syntax::ast::Arg] = if let Some((k, l)) = preset {
            keys.extend(k);
            label_tpl = l;
            &[]
        } else {
            &e.args
        };
        for (i, a) in args.iter().enumerate() {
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
            } else if kind == ListKind::Enumerate && short_labels && !o.contains('=') {
                // the enumerate package's `[(i)]`, enumitem's with `shortlabels`; a
                // known key alone (`[nosep]`) stays a key (SPEC §5.3)
                let t = o.trim();
                if !t.is_empty() && !LIST_FLAG_KEYS.contains(&t) {
                    mini = Some(t.to_string());
                    continue;
                }
            }
            keys.extend(keyval::pairs(&o));
        }
        self.beamer_list(beamer_spec, true);
        let mut opts = ListOpts {
            inline,
            ..ListOpts::default()
        };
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
                "rightmargin" => opts.right_margin = Some(v.clone()),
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
        type Cur = Option<(
            Vec<Node>,
            bool,
            Option<crate::packages::beamer::Cover>,
            bool,
        )>;
        let mut cur_label: Cur = None;
        // declarations before the first `\item` (`\begin{trivlist}\footnotesize ..`):
        // they hold for the whole list group (SPEC §5.3)
        let mut pre_decls: Vec<Node> = Vec::new();
        let flush = |b: &mut Self,
                     items: &mut Vec<Item>,
                     cur_body: &mut Vec<NodeId>,
                     cur: &mut Cur,
                     pre: &mut Vec<Node>| {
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
                    let mark = |c| Node::Beamer(Box::new(crate::packages::beamer::BNode::Cover(c)));
                    label.insert(0, mark(Some(cv)));
                    nodes.push(mark(None));
                }
                items.push(Item {
                    label,
                    explicit,
                    body: nodes,
                    indent: None,
                });
            } else if items.is_empty() {
                let ids = std::mem::take(cur_body);
                let mut nodes = Vec::new();
                b.list(&ids, &mut nodes);
                pre.extend(nodes.into_iter().filter(|n| {
                    matches!(
                        n,
                        Node::Font(_)
                            | Node::Par(_)
                            | Node::SetLength { .. }
                            | Node::Color(_)
                            | Node::Language(_)
                    )
                }));
            } else {
                cur_body.clear();
            }
        };
        // the body, with beamer's `\uncover<..>{\item ..}` wrappers opened in place
        let mut queue: std::collections::VecDeque<(
            NodeId,
            Option<crate::packages::beamer::Cover>,
        )> = e.body.iter().map(|&id| (id, None)).collect();
        while let Some((id, wrap)) = queue.pop_front() {
            if self.beamer_on() {
                if let Some(inner) = self.beamer_item_wrapper(id) {
                    if let crate::packages::beamer::Wrapped::Shown(ids, cover) = inner {
                        for &i in ids.iter().rev() {
                            queue.push_front((i, cover.or(wrap)));
                        }
                    }
                    continue;
                }
            }
            if self.ast.command_name(id) == Some("item") {
                flush(
                    self,
                    &mut items,
                    &mut cur_body,
                    &mut cur_label,
                    &mut pre_decls,
                );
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
        flush(
            self,
            &mut items,
            &mut cur_body,
            &mut cur_label,
            &mut pre_decls,
        );
        self.beamer_list(None, false);
        if !pre_decls.is_empty() {
            let label_decls: Vec<Node> = pre_decls
                .iter()
                .filter(|n| matches!(n, Node::Font(_) | Node::Color(_)))
                .cloned()
                .collect();
            for it in &mut items {
                it.label.splice(0..0, label_decls.iter().cloned());
                it.body.splice(0..0, pre_decls.iter().cloned());
            }
        }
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
            opts: Box::new(opts),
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

    pub(crate) fn item_label(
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
                let class_label = self.class_item_label("enum", depth, counter);
                let text = match (tpl, class_label) {
                    (Some(t), _) => expand_label_template(t, n),
                    (None, Some(t)) => t,
                    (None, None) => match depth {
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
                        cur.value = self.counters.the(counter);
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
                if let Some(t) = self.class_item_label("item", depth, counter) {
                    return self.label_nodes(&t);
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

    /// The label a class or the preamble gave `\labelitemi`.. or `\labelenumi`..
    /// (SPEC §5.8 "Redefinitions"): its text, with `\theenumi`.. replaced by the
    /// counter's value; `None` when it is not redefined or is the kernel's.
    fn class_item_label(&self, kind: &str, depth: u8, counter: &str) -> Option<String> {
        let level = ["i", "ii", "iii", "iv"].get(usize::from(depth.max(1)) - 1)?;
        let src = self.settings.names.get(&format!("label{kind}{level}"))?;
        let src = src.trim();
        let kernel = match (kind, depth) {
            ("item", 1) => &["\\textbullet", "$\\bullet$", "\\textbullet "][..],
            ("item", 2) => &[
                "\\normalfont \\bfseries \\textendash",
                "\\normalfont\\bfseries\\textendash",
                "\\bfseries\\textendash",
                "\\textendash",
            ][..],
            ("item", 3) => &["\\textasteriskcentered", "$\\ast$"][..],
            ("item", _) => &["\\textperiodcentered", "$\\cdot$"][..],
            (_, 1) => &["\\theenumi.", "\\theenumi ."][..],
            (_, 2) => &["(\\theenumii)"][..],
            (_, 3) => &["\\theenumiii."][..],
            _ => &["\\theenumiv."][..],
        };
        if src.is_empty() || kernel.contains(&src) {
            return None;
        }
        if kind == "item" {
            return Some(src.to_string());
        }
        // `\theenumi` and `\p@enumi`-free label text: the counter's formatted value
        let the = format!("\\the{counter}");
        if !src.contains(&the) || src.replace(&the, "").contains('\\') {
            return None;
        }
        Some(src.replace(&the, &self.counters.the(counter)))
    }

    /// Converts a label template text (possibly with `$\star$`) to nodes by reparsing it.
    pub(crate) fn label_nodes(&mut self, text: &str) -> Vec<Node> {
        // simple cases need no reparse
        if !needs_reparse(text) {
            return vec![Node::Text(text.to_string())];
        }
        let ast = self.snippet(text);
        self.snippet_nodes(&ast).0
    }

    /// The expanded AST of snippet `text`, parsed and expanded once per text.
    fn snippet(&mut self, text: &str) -> std::rc::Rc<Ast> {
        if let Some(a) = self.snippets.get(text) {
            return std::rc::Rc::clone(a);
        }
        let a = std::rc::Rc::new(expand_snippet(text));
        self.snippets
            .insert(text.to_string(), std::rc::Rc::clone(&a));
        a
    }

    /// Builds the snippet `ast` with a sub-builder in its initial state but for this
    /// builder's counters, class and language; also returns whether it read a counter.
    fn snippet_nodes(&mut self, ast: &Ast) -> (Vec<Node>, bool) {
        let mut sink = DiagSink::new();
        let counters = self.counters.clone();
        counters.reset_read();
        let mut sub = Builder::with_counters(ast, &mut sink, self.opts.clone(), counters);
        sub.class = self.class.clone();
        sub.language.clone_from(&self.language);
        let mut out = Vec::new();
        let children = ast.root_children().to_vec();
        sub.list(&children, &mut out);
        let read = sub.counters.was_read();
        drop(sub);
        // math inside a label refers to the sub-AST; render it as text where possible
        resolve_foreign_math(ast, &mut out);
        (out, read)
    }

    /// An index entry's display text as nodes ([`Self::label_nodes`]). A display text
    /// recurs throughout a manual: its nodes are kept when building it read no counter,
    /// as they then depend only on the text, the class and the language. The first call
    /// parses and expands the display texts of all the document's `\index` commands on
    /// worker threads.
    fn index_nodes(&mut self, text: &str) -> Vec<Node> {
        if !needs_reparse(text) {
            return vec![Node::Text(text.to_string())];
        }
        if !self.index_prefetched {
            self.index_prefetched = true;
            self.prefetch_index_snippets();
        }
        if let Some((class, language, nodes)) = self.index_memo.get(text) {
            if *class == self.class && *language == self.language {
                return nodes.clone();
            }
        }
        let ast = self.snippet(text);
        let (nodes, read) = self.snippet_nodes(&ast);
        if !read {
            self.index_memo.insert(
                text.to_string(),
                (self.class.clone(), self.language.clone(), nodes.clone()),
            );
        }
        nodes
    }

    /// Parses and expands the display texts of every `\index` command of the document
    /// (in the expanded AST, so whatever macros wrote them) on worker threads, into the
    /// snippet cache: a snippet's expansion depends on its text only.
    fn prefetch_index_snippets(&mut self) {
        let ast = self.ast;
        let st = self.opts.index_style;
        let mut seen = std::collections::HashSet::new();
        let mut texts = Vec::new();
        for i in 0..ast.len() {
            let id = NodeId(i as u32);
            let NodeKind::Command(c) = ast.kind(id) else {
                continue;
            };
            if ast.str(c.name) != "index" {
                continue;
            }
            let Some(raw) = self.arg_src(c.args.last()) else {
                continue;
            };
            for (_, disp) in index_levels(&raw, st).0 {
                if needs_reparse(&disp)
                    && !self.snippets.contains_key(&disp)
                    && seen.insert(disp.clone())
                {
                    texts.push(disp);
                }
            }
        }
        let threads = std::thread::available_parallelism()
            .map_or(1, std::num::NonZero::get)
            .min(8);
        if texts.len() < 32 || threads < 2 {
            return;
        }
        let chunk = texts.len().div_ceil(threads);
        let asts: Vec<Ast> = std::thread::scope(|s| {
            let jobs: Vec<_> = texts
                .chunks(chunk)
                .map(|c| s.spawn(move || c.iter().map(|t| expand_snippet(t)).collect::<Vec<_>>()))
                .collect();
            jobs.into_iter()
                .flat_map(|j| j.join().unwrap_or_default())
                .collect()
        });
        if asts.len() == texts.len() {
            for (t, a) in texts.into_iter().zip(asts) {
                self.snippets.insert(t, std::rc::Rc::new(a));
            }
        }
    }

    // ---------------------------------------------------------------- tabular

    pub(crate) fn spec_tokens(&self, ids: &[NodeId], out: &mut Vec<SpecTok>, depth: u32) {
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

    pub(crate) fn group_text(&self, g: &[NodeId]) -> String {
        self.src(g).trim().to_string()
    }

    /// Parses a column specification (array package syntax).
    pub(crate) fn parse_colspec(&mut self, ids: &[NodeId]) -> (Vec<Column>, u8, Option<Vec<Node>>) {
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

    pub(crate) fn expand_coltypes(&self, toks: Vec<SpecTok>, depth: u32) -> Vec<SpecTok> {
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
                    // `*3{spec}`: an unbraced count (one digit token each)
                    let mut j = i + 1;
                    let mut digits = String::new();
                    while let Some(SpecTok::Char(d)) = toks.get(j) {
                        if !d.is_ascii_digit() {
                            break;
                        }
                        digits.push(*d);
                        j += 1;
                    }
                    if let (false, Some(SpecTok::Group(s))) = (digits.is_empty(), toks.get(j)) {
                        let n: usize = digits.parse().unwrap_or(1);
                        let mut inner = Vec::new();
                        self.spec_tokens(s, &mut inner, depth);
                        for _ in 0..n.min(64) {
                            out.extend(inner.iter().cloned());
                        }
                        i = j + 1;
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
    pub(crate) fn tabular(
        &mut self,
        name: &str,
        e: &Environment,
    ) -> Option<(Tabular, Vec<(usize, AuthorSep)>)> {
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
        let mut seps = Vec::new();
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
            for vrow in self.author_rows(&rs) {
                if let Some(k) = vrow.sep {
                    seps.push((rows.len(), k));
                }
                let row = vrow;
                let mut rules = Vec::new();
                let mut cells = Vec::new();
                let mut skip_row = false;
                for (ci, content) in row.cells.iter().enumerate() {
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
        Some((
            Tabular {
                kind,
                width,
                pos,
                columns,
                trailing_rules,
                trailing_sep,
                rows,
                caption,
                head_rows,
            },
            seps,
        ))
    }

    /// The rows of a tabular as cells of AST nodes, split at the author separators of
    /// a title block (SPEC §5.7): the kernel's `\and` (`\end{tabular}\hskip 1em
    /// \@plus.17fil\begin{tabular}[t]{c}`) and the `\And`/`\AND` of the `NeurIPS` and
    /// ICLR styles (`\end{tabular}\hfil\linebreak[0 or 4]\hfil\begin{tabular}[t]{c}`
    /// with the opening's `\bf\rule{\z@}{24\p@}`), whose unbalanced definitions the
    /// class-author subset cannot run. A separator ends the tabular: the rows after it
    /// form a new one (`sep` of its first row) that starts with the declarations and
    /// struts the first one started with.
    fn author_rows(&self, rs: &[NodeId]) -> Vec<VRow> {
        let sep_of = |id: NodeId| match self.ast.command_name(id) {
            Some("and") => Some(AuthorSep::And),
            Some("And") => Some(AuthorSep::Soft),
            Some("AND") => Some(AuthorSep::Hard),
            _ => None,
        };
        let mut out: Vec<VRow> = Vec::new();
        let mut prefix: Option<Vec<NodeId>> = None;
        for &r in rs {
            let NodeKind::Row(row) = self.ast.kind(r) else {
                continue;
            };
            let mut cur = VRow {
                cells: Vec::new(),
                end: row.end,
                sep: None,
            };
            for &cell in &row.cells {
                let NodeKind::Cell(content) = self.ast.kind(cell) else {
                    continue;
                };
                if prefix.is_none() {
                    // the declarations and rules the tabular opens with
                    prefix = Some(
                        content
                            .iter()
                            .copied()
                            .take_while(|&id| match self.ast.kind(id) {
                                NodeKind::Space => true,
                                NodeKind::Command(c) => {
                                    sep_of(id).is_none()
                                        && (c.args.iter().all(|a| a.nodes().is_none())
                                            || self.s(c.name) == "rule")
                                }
                                _ => false,
                            })
                            .collect(),
                    );
                }
                let mut seg: Vec<NodeId> = Vec::new();
                for &id in content {
                    if let Some(k) = sep_of(id) {
                        // the material before ends the tabular's last row
                        let before = seg.iter().any(|&n| {
                            !matches!(
                                self.ast.kind(n),
                                NodeKind::Space | NodeKind::Comment(_) | NodeKind::ParBreak
                            )
                        }) || !cur.cells.is_empty();
                        if before {
                            cur.cells.push(std::mem::take(&mut seg));
                            let done = std::mem::replace(
                                &mut cur,
                                VRow {
                                    cells: Vec::new(),
                                    end: row.end,
                                    sep: None,
                                },
                            );
                            out.push(VRow { end: None, ..done });
                        }
                        seg = prefix.clone().unwrap_or_default();
                        cur.sep = Some(k);
                        continue;
                    }
                    seg.push(id);
                }
                cur.cells.push(seg);
            }
            out.push(cur);
        }
        out
    }

    pub(crate) fn rule_of(&self, name: &str, c: &Command) -> Option<HRule> {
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
            // TeX's \noalign between rows: the vertical space or rule it holds (SPEC §5.8, tabular)
            "noalign" => {
                let src = self.arg_src(c.args.first()).unwrap_or_default();
                // the expander writes `\vskip 4pt` as `\par\vskip{4pt}`
                let t = src.trim().trim_start_matches("\\par").trim();
                let len = if let Some(l) = t
                    .strip_prefix("\\vskip")
                    .or_else(|| t.strip_prefix("\\vspace*"))
                    .or_else(|| t.strip_prefix("\\vspace"))
                {
                    l.trim()
                        .trim_start_matches('{')
                        .trim_end_matches('}')
                        .trim()
                        .to_owned()
                } else {
                    match t {
                        "\\smallskip" => "\\smallskipamount".to_owned(),
                        "\\medskip" => "\\medskipamount".to_owned(),
                        "\\bigskip" => "\\bigskipamount".to_owned(),
                        "\\hrule" => return Some(HRule::Hline),
                        _ => return None,
                    }
                };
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

    pub(crate) fn math_env(&mut self, name: &str, e: &Environment) -> MathEnv {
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
                                    // the tag's text: plain text, or the characters of its
                                    // formulas and commands' arguments (not their source)
                                    let t = self.ast.plain_text(k).unwrap_or_else(|| {
                                        let mut t = String::new();
                                        tag_text(self.ast, k, &mut t, 0);
                                        t
                                    });
                                    tag = Some(t.trim().to_string());
                                }
                            }
                            _ => {}
                        }
                    }
                });
            }
            // a trailing empty row (after the last \\) is a row and is numbered:
            // amsmath's `\math@cr` and the kernel's `\@@eqncr` end the body with a
            // `\cr` (SPEC §5.6)
            let number = if let Some(t) = tag {
                Some(t)
            } else if star || notag || base == "displaymath" {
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

/// LaTeX's `\fnsymbol`: `*`, `†`, `‡`, `§`, `¶`, `‖`, then doubled.
pub(crate) fn fnsymbol(n: usize) -> String {
    const S: [&str; 9] = ["*", "†", "‡", "§", "¶", "‖", "**", "††", "‡‡"];
    S.get(n.wrapping_sub(1))
        .map_or_else(|| n.to_string(), |s| (*s).to_string())
}

fn a_off(args: &[Arg]) -> usize {
    // \counterwithin* has a star argument first, amsmath's \numberwithin[format] an
    // optional one
    args.iter()
        .take_while(|a| matches!(a.shape, ArgShape::Star | ArgShape::Bracket))
        .count()
}

#[derive(Clone, Debug)]
pub(crate) enum SpecTok {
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

/// enumitem keys that take no value, so `[nosep]` is no short label.
const LIST_FLAG_KEYS: &[&str] = &[
    "nosep",
    "noitemsep",
    "nolistsep",
    "wide",
    "resume",
    "resume*",
];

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
        "@listi" | "@listI" => 1,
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

/// The index of the `\endgroup` in `ids` that closes the `\begingroup` at `ids[i]`, if
/// it is in the same list (nested pairs counted); `None` if it is elsewhere (in a macro
/// argument, another environment), where the group is not modelled.
fn matching_endgroup(ast: &folio_syntax::Ast, ids: &[NodeId], i: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (j, &id) in ids.iter().enumerate().skip(i) {
        match ast.command_name(id) {
            Some("begingroup") => depth += 1,
            Some("endgroup") => {
                depth -= 1;
                if depth == 0 {
                    return Some(j);
                }
            }
            _ => {}
        }
    }
    None
}

/// The `<number>` after `\char` at `ids[i..]` (TeX §440: decimal, `'`octal, `"`hex, or
/// `` ` `` and a character or one-character command), with the one optional space after
/// it; returns the code and the index after it.
/// The integer after `\penalty` at `ids[i..]`: digits with an optional sign (the text
/// after them, with TeX's one optional space eaten, is returned), or the kernel's
/// constants `\@M`, `\@m`, `\z@`, `\@lowpenalty`, `\@medpenalty`, `\@highpenalty`
/// (after an optional `-`). Returns the value, the rest of the text and the index after.
fn penalty_value(
    ast: &folio_syntax::Ast,
    ids: &[NodeId],
    mut i: usize,
) -> Option<(i32, Option<String>, usize)> {
    while ids
        .get(i)
        .is_some_and(|&id| matches!(ast.kind(id), NodeKind::Space))
    {
        i += 1;
    }
    let first = *ids.get(i)?;
    let constant = |name: &str| -> Option<i32> {
        Some(match name {
            "@M" => 10_000,
            "@m" => 1000,
            "z@" => 0,
            "@lowpenalty" => 51,
            "@medpenalty" => 151,
            "@highpenalty" => 301,
            _ => return None,
        })
    };
    let skip_space = |j: usize| {
        if ids
            .get(j)
            .is_some_and(|&id| matches!(ast.kind(id), NodeKind::Space))
        {
            j + 1
        } else {
            j
        }
    };
    match ast.kind(first) {
        NodeKind::Command(c) => {
            let v = constant(ast.str(c.name))?;
            Some((v, None, skip_space(i + 1)))
        }
        NodeKind::Text(t) => {
            let t = ast.str(*t);
            let (neg, body) = match t.strip_prefix('-') {
                Some(b) => (true, b),
                None => (false, t.strip_prefix('+').unwrap_or(t)),
            };
            if body.is_empty() && neg {
                // `-\@M`
                let v = constant(ast.command_name(*ids.get(i + 1)?)?)?;
                return Some((-v, None, skip_space(i + 2)));
            }
            let digits: String = body.chars().take_while(char::is_ascii_digit).collect();
            if digits.is_empty() {
                return None;
            }
            let v: i32 = digits.parse().ok()?;
            let v = if neg { -v } else { v };
            let rest = &body[digits.len()..];
            if rest.is_empty() {
                Some((v, None, skip_space(i + 1)))
            } else {
                // one optional space after the number (TeX §443)
                let rest = rest.strip_prefix(' ').unwrap_or(rest);
                Some((v, (!rest.is_empty()).then(|| rest.to_string()), i + 1))
            }
        }
        _ => None,
    }
}

fn char_code(ast: &folio_syntax::Ast, ids: &[NodeId], mut i: usize) -> Option<(u32, usize)> {
    while ids
        .get(i)
        .is_some_and(|&id| matches!(ast.kind(id), NodeKind::Space))
    {
        i += 1;
    }
    let first = ids.get(i).copied()?;
    let text = match ast.kind(first) {
        NodeKind::Text(t) => ast.str(*t),
        _ => return None,
    };
    let after = |j: usize| {
        // one optional space ends the number (TeX §443)
        if ids
            .get(j)
            .is_some_and(|&id| matches!(ast.kind(id), NodeKind::Space))
        {
            j + 1
        } else {
            j
        }
    };
    if let Some(rest) = text.strip_prefix('`') {
        let code = match rest.chars().next() {
            Some(c) if rest.chars().count() == 1 => u32::from(c),
            None => {
                let name = ast.command_name(*ids.get(i + 1)?)?;
                let mut cs = name.chars();
                let c = cs.next()?;
                if cs.next().is_some() {
                    return None;
                }
                return Some((u32::from(c), after(i + 2)));
            }
            _ => return None,
        };
        return Some((code, after(i + 1)));
    }
    let (radix, digits) = match text.as_bytes().first()? {
        b'\'' => (8, &text[1..]),
        b'"' => (16, &text[1..]),
        b'0'..=b'9' => (10, text),
        _ => return None,
    };
    // the whole text node must be the number (`\char92b` is rare; leave it alone)
    let code = u32::from_str_radix(digits, radix).ok()?;
    Some((code, after(i + 1)))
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
                // character-code parameters: the value is read and has no effect on
                // the fixed character classes (§2.2), `\endlinechar=-1` prints nothing
                | "endlinechar"
                | "newlinechar"
                | "escapechar"
        )
        || is_inert_int_param(name)
}

/// The integer parameters of TeX, e-TeX and pdfTeX that folio reads nowhere (SPEC §4.4,
/// D-120): `\savingvdiscards=1` (flushend), `\predisplaydirection`, `\lastlinefit`,
/// `\tracingonline`.. are assignments, never text.
pub(crate) fn is_inert_int_param(name: &str) -> bool {
    matches!(
        name,
        "doublehyphendemerits"
            | "finalhyphendemerits"
            | "adjdemerits"
            | "mag"
            | "delimiterfactor"
            | "showboxbreadth"
            | "showboxdepth"
            | "pausing"
            | "tracingonline"
            | "tracingmacros"
            | "tracingstats"
            | "tracingparagraphs"
            | "tracingpages"
            | "tracingoutput"
            | "tracinglostchars"
            | "tracingcommands"
            | "tracingrestores"
            | "outputpenalty"
            | "maxdeadcycles"
            | "hangafter"
            | "floatingpenalty"
            | "globaldefs"
            | "fam"
            | "defaulthyphenchar"
            | "defaultskewchar"
            | "holdinginserts"
            | "errorcontextlines"
            | "tracingassigns"
            | "tracinggroups"
            | "tracingifs"
            | "tracingscantokens"
            | "tracingnesting"
            | "predisplaydirection"
            | "lastlinefit"
            | "savingvdiscards"
            | "savinghyphcodes"
            | "TeXXeTstate"
            | "predisplaypenalty"
            | "postdisplaypenalty"
            | "pdfoutput"
            | "pdfminorversion"
            | "pdfcompresslevel"
            | "pdfobjcompresslevel"
            | "pdfdecimaldigits"
            | "pdfimageresolution"
            | "pdfpkresolution"
            | "pdfadjustspacing"
            | "pdfprotrudechars"
            | "pdftracingfonts"
            | "pdfuniqueresname"
            | "pdfgentounicode"
            | "pdfdraftmode"
            | "pdfinclusioncopyfonts"
            | "pdfpagebox"
            | "pdfforcepagebox"
            | "pdfinclusionerrorlevel"
            | "pdfsuppresswarningpagegroup"
            | "pdfimagehicolor"
            | "pdfimageapplygamma"
            | "pdfimagegamma"
            | "pdfprependkern"
            | "pdfappendkern"
            | "pdfsuppressptexinfo"
    )
}

/// The value of a kernel constant used as a register value (`\tolerance\@M`,
/// `\savingvdiscards=\@ne`, `\parindent\z@`): its digits, or a dimension for lengths.
fn register_constant(name: &str, length: bool) -> Option<&'static str> {
    Some(match (name, length) {
        ("z@", true) => "0pt",
        ("p@", true) => "1pt",
        ("maxdimen", true) => "16383.99999pt",
        ("z@", false) => "0",
        ("@ne", false) => "1",
        ("m@ne", false) => "-1",
        ("tw@", false) => "2",
        ("thr@@", false) => "3",
        ("sixt@@n", false) => "16",
        ("@m", false) => "1000",
        ("@M", false) => "10000",
        ("@MM", false) => "20000",
        ("@cclv", false) => "255",
        ("@cclvi", false) => "256",
        _ => return None,
    })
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
            | "DeclareTextFontCommand"
            | "DeclareOldFontCommand"
            | "DeclareErrorFont"
            | "SetSymbolFont"
            | "SetMathAlphabet"
            | "DeclareSymbolFontAlphabet"
            | "DeclareMathVersion"
            | "addtocontents"
            | "bibitem"
            | "newlength"
            | "DeclareMathOperator"
            // messages go to the log, never to the page (a style's `\AtBeginDocument`
            // check of the class options)
            | "PackageWarning"
            | "PackageWarningNoLine"
            | "PackageInfo"
            | "PackageError"
            | "ClassWarning"
            | "ClassWarningNoLine"
            | "ClassInfo"
            | "ClassError"
            | "GenericWarning"
            | "GenericInfo"
            | "GenericError"
            // a write to the `.aux` file (a class's label macros)
            | "protected@write"
            // cleveref's name settings (a style's `\AtEndPreamble`)
            | "crefname"
            | "Crefname"
            | "crefformat"
            | "Crefformat"
            | "crefalias"
            | "creflabelformat"
            // the kernel's `\labelformat` (2019): defined, so varioref keeps the kernel's
            // `\refstepcounter`; the format of `\ref` itself is not modelled
            | "labelformat"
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
                let mut script = false;
                for &id in body.iter() {
                    if let NodeKind::MathSymbol { name, .. } = ast.kind(id) {
                        let s = ast.str(*name);
                        if s == "scriptstyle" {
                            script = true;
                        } else {
                            syms.push(s.to_string());
                        }
                    } else if let NodeKind::Command(c) = ast.kind(id) {
                        script |= ast.str(c.name) == "scriptstyle";
                    }
                }
                if script {
                    // `$\scriptstyle\bullet$` (IEEEtran's \labelitemi): the symbol in the
                    // script size
                    let mut one = [Node::Math {
                        body: body.clone(),
                        display: false,
                    }];
                    if let Node::Math { body: b, .. } = &mut one[0] {
                        b.retain(|&id| match ast.kind(id) {
                            NodeKind::MathSymbol { name, .. } => ast.str(*name) != "scriptstyle",
                            NodeKind::Command(c) => ast.str(c.name) != "scriptstyle",
                            _ => true,
                        });
                    }
                    resolve_foreign_math(ast, &mut one);
                    let [sym] = one;
                    *n = Node::Group(vec![Node::Font(FontDecl::Size(Size::Script)), sym]);
                    continue;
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
pub(crate) fn kernel_constant(name: &str) -> Option<&'static str> {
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
pub(crate) fn replace_constants(src: &str) -> String {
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
    pub(crate) fn native_table_definition(&mut self, name: &str, body: &[NodeId]) {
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
                // the class's \normalsize ends with `\let\@listi\@listI`, which resets
                // the first-level list skips; a redefinition without it keeps them
                let src = self.src(body);
                self.settings.normalsize_keeps_listi =
                    name == "normalsize" && !src.contains("@listI") && !src.contains("@listi");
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
        // amsart/amsbook: `\linespacing` (the normal `\baselineskip`) and
        // `\normalparindent` in the arguments are lengths in pt (SPEC §5.8)
        let ams = self.class.family == crate::tree::ClassFamily::Ams;
        let ams_len = |s: String| -> String {
            if !ams {
                return s;
            }
            let ls = crate::class::ams_baselineskip(self.class.size).0;
            let pi = if self.class.name == "amsart" { 12 } else { 18 };
            let s = s.replace("\\normalparindent", &format!("{pi}pt"));
            let mut out = String::new();
            let mut rest = s.as_str();
            while let Some(i) = rest.find("\\linespacing") {
                let head = &rest[..i];
                let k = head
                    .rfind(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
                    .map_or(0, |k| k + 1);
                let f = match &head[k..] {
                    "" => 1.0,
                    "-" => -1.0,
                    x => x.parse::<f64>().unwrap_or(1.0),
                };
                out.push_str(&head[..k]);
                out.push_str(&format!("{:.5}pt", f * f64::from(ls) / 65536.0));
                rest = &rest[i + "\\linespacing".len()..];
            }
            out.push_str(rest);
            out
        };
        let a = |i: usize| ams_len(self.arg_src(c.args.get(i)).unwrap_or_default());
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
        let mut st = crate::class::SectionStyle {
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
        // `\color{name}` in the style: coloured headings (a class's own copy)
        st.color = style.find("\\color{").and_then(|i| {
            let rest = &style[i + "\\color{".len()..];
            rest.find('}').map(|j| rest[..j].trim().to_string())
        });
        // a run-in title's space is the negative afterskip (`-.5em`)
        if neg_after && a(4).contains("em") {
            st.run_in_space = Some(after.0);
        }
        if ams {
            // skips given in pt (`\linespacing`), and the class's `\@sect`: its number
            // `1.\enspace`.. and the period after a run-in title stay
            let (b, f) = (a(3), a(4));
            st.abs = !b.contains("ex") && !f.contains("ex");
            if let Some(old) = self.settings.section_styles.get(&level) {
                st.run_in_punct = old.run_in_punct;
                st.num_suffix.clone_from(&old.num_suffix);
                st.num_sep = old.num_sep;
                st.indent_after = old.indent_after;
            }
        }
        self.settings.section_styles.insert(level, st);
        // the level decides the numbering (`secnumdepth`) and the style used
        let usual = match name {
            "part" => -1,
            "chapter" => 0,
            "section" => 1,
            "subsection" => 2,
            "subsubsection" => 3,
            "paragraph" => 4,
            "subparagraph" => 5,
            _ => level,
        };
        if level != usual {
            self.heading_levels.insert(name.to_string(), level);
        }
    }

    /// `\abovedisplayskip 7\p@ ...` in a `\normalsize` definition: preamble lengths.
    pub(crate) fn display_skips(&mut self, body: &[NodeId]) {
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

/// Environments a `\let\oldX=\X` alias can stand for (the builder's own).
fn is_known_env(name: &str) -> bool {
    matches!(
        name,
        "thebibliography"
            | "itemize"
            | "enumerate"
            | "description"
            | "abstract"
            | "quote"
            | "quotation"
            | "center"
            | "figure"
            | "table"
            | "tabular"
            | "equation"
            | "align"
            | "theindex"
    )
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

/// A tabular row as cells of AST nodes ([`Builder::author_rows`]).
struct VRow {
    cells: Vec<Vec<NodeId>>,
    end: Option<NodeId>,
    /// An author separator before this row: it starts a new tabular.
    sep: Option<AuthorSep>,
}

/// The author separators of a title block (SPEC §5.7).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum AuthorSep {
    /// The kernel's `\and`: `\hskip 1em plus .17fil`.
    And,
    /// `\And`: `\hfil\linebreak[0]\hfil`.
    Soft,
    /// `\AND`: `\hfil\linebreak[4]\hfil`.
    Hard,
}
