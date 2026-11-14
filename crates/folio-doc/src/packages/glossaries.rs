//! glossaries and acronym (SPEC §5.8): entries and abbreviations, first-use expansion,
//! and the printed lists (no makeglossaries: folio sorts and lists the entries itself).
//!
//! glossaries: `\newglossaryentry{l}{name=..,description=..,text=..,first=..,plural=..,
//! sort=..,symbol=..}`, `\newacronym{l}{short}{long}`; `\gls`, `\glspl` and their
//! capitalised forms expand an entry (an abbreviation's first use is `long (short)`),
//! `\glstext`/`\glsfirst`/`\acrshort`/`\acrlong`/`\acrfull` and `\glsentry..` do not change
//! the first-use flag. `\printglossary[type=..,title=..]`, `\printglossaries` and
//! `\printacronyms` set the entries that are used anywhere in the document (`\glsaddall`:
//! all), as an unnumbered chapter (or section) with a description list: the name, the
//! description and the pages of the uses.
//!
//! acronym: `\acro{l}[short]{long}` in the `acronym` environment (which is also the
//! printed list: all entries, or with `printonlyused` the used ones), `\ac`, `\acf`,
//! `\acs`, `\acl`, `\acp`, `\acfp`, `\acsp`, `\aclp` (and `\Ac..`).
//!
//! Entry points: `MODULE` (commands and the `acronym` environment), state
//! `GlsState` (`b.pkg.gls`); signatures `glossaries.sig`, `acronym.sig`. The page lists
//! are labels at the uses and a multi-key `\pageref` (`typeset/inline.rs`).

use super::{Call, EnvCall, Load, Module};
use crate::build::Builder;
use crate::keyval::{self, Piece};
use crate::tree::{Item, ListKind, ListOpts, Node, RefKind};
use folio_syntax::ast::{ArgShape, ArgValue};
use folio_syntax::{NodeId, NodeKind};
use std::collections::{HashMap, HashSet};

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["glossaries", "glossaries-extra", "acronym"],
    load: Some(load),
    commands: &[
        (
            &[
                "newglossaryentry",
                "longnewglossaryentry",
                "provideglossaryentry",
            ],
            new_entry,
        ),
        (&["newacronym", "newabbreviation"], new_acronym),
        (&["acro", "acrodef", "newacro"], acro),
        (USES, reference),
        (&["glsadd"], glsadd),
        (&["glsaddall"], glsaddall),
        (
            &[
                "glsreset",
                "glslocalreset",
                "glsunset",
                "glslocalunset",
                "acreset",
                "acused",
            ],
            reset,
        ),
        (
            &["glsresetall", "glsunsetall", "acresetall", "acuseall"],
            reset_all,
        ),
        (
            &[
                "printglossary",
                "printglossaries",
                "printacronyms",
                "printnoidxglossary",
                "printnoidxglossaries",
                "printunsrtglossary",
                "printunsrtglossaries",
            ],
            print,
        ),
        (
            &[
                "makeglossaries",
                "makenoidxglossaries",
                "setglossarystyle",
                "glossarystyle",
                "setacronymstyle",
                "setabbreviationstyle",
                "newglossary",
                "newglossarystyle",
                "glssetwidest",
                "glsdisablehyper",
                "glsenablehyper",
                "glstoctrue",
                "glstocfalse",
                "GlsSetQuote",
                "acroplural",
            ],
            super::ignore,
        ),
    ],
    environments: &[(&["acronym"], acronym_env)],
    ..Module::EMPTY
};

/// The commands that refer to an entry (the first brace argument is its label).
const USES: &[&str] = &[
    "gls",
    "Gls",
    "GLS",
    "glspl",
    "Glspl",
    "GLSpl",
    "glstext",
    "Glstext",
    "glsfirst",
    "Glsfirst",
    "glsname",
    "Glsname",
    "glsdesc",
    "Glsdesc",
    "glssymbol",
    "Glssymbol",
    "glsplural",
    "Glsplural",
    "acrshort",
    "Acrshort",
    "acrlong",
    "Acrlong",
    "acrfull",
    "Acrfull",
    "acrshortpl",
    "Acrshortpl",
    "acrlongpl",
    "Acrlongpl",
    "acrfullpl",
    "Acrfullpl",
    "glsentryname",
    "Glsentryname",
    "glsentrytext",
    "Glsentrytext",
    "glsentrydesc",
    "Glsentrydesc",
    "glsentrysymbol",
    "glsentryshort",
    "glsentrylong",
    "glsentryplural",
    "glslink",
    "glsdisp",
    "ac",
    "Ac",
    "acs",
    "acl",
    "Acl",
    "acf",
    "Acf",
    "acp",
    "Acp",
    "acsp",
    "aclp",
    "Aclp",
    "acfp",
    "Acfp",
    "acsu",
    "aclu",
    "acfi",
];

/// A value: keyval pieces of the source.
type Val = Vec<Piece<NodeId>>;

/// One entry (a glossary term or an abbreviation).
#[derive(Debug, Default)]
struct Entry {
    /// The glossary (`main`, `acronym`, ...).
    ty: String,
    name: Val,
    text: Option<Val>,
    first: Option<Val>,
    plural: Option<Val>,
    first_plural: Option<Val>,
    desc: Val,
    symbol: Option<Val>,
    /// Abbreviations: short and long forms.
    short: Option<Val>,
    long: Option<Val>,
    /// The sort key.
    sort: String,
}

/// The modules' state (`b.pkg.gls`).
#[derive(Debug, Default)]
pub(crate) struct GlsState {
    entries: HashMap<String, Entry>,
    /// Labels in definition order.
    order: Vec<String>,
    /// Entries used once already (the first-use flag is off).
    used: HashSet<String>,
    /// The labels of an entry's uses (for the page list).
    uses: HashMap<String, Vec<String>>,
    /// Labels referenced anywhere in the document, in order (scanned on first need).
    referenced: Option<Vec<String>>,
    /// `\glsaddall` was given.
    add_all: bool,
    /// glossaries `sort=use` / `sort=def`.
    sort: Sort,
    /// glossaries `toc`.
    toc: bool,
    /// glossaries `nopostdot` (default: a full stop after the description).
    no_post_dot: bool,
    /// glossaries `nonumberlist`.
    no_number_list: bool,
    /// glossaries `acronym`: abbreviations go to their own `acronym` list.
    acronym_list: bool,
    /// acronym `printonlyused`.
    only_used: bool,
    /// Inside the `acronym` environment: its lines so far.
    env_items: Option<Vec<Item>>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Sort {
    #[default]
    Standard,
    Use,
    Def,
}

fn load(b: &mut Builder<'_>, l: &Load<'_>) {
    let g = &mut b.pkg.gls;
    for o in l.options {
        let (k, v) = o.split_once('=').unwrap_or((o, ""));
        match (k.trim(), v.trim()) {
            ("toc", "" | "true") => g.toc = true,
            ("nopostdot", "" | "true") | ("postdot", "false") => g.no_post_dot = true,
            ("nonumberlist", "" | "true") => g.no_number_list = true,
            ("acronym" | "acronyms", "" | "true") => g.acronym_list = true,
            ("sort", "use") => g.sort = Sort::Use,
            ("sort", "def") => g.sort = Sort::Def,
            ("printonlyused", _) => g.only_used = true,
            _ => {}
        }
    }
}

fn label_of(b: &Builder<'_>, call: &Call<'_>) -> Option<String> {
    let arg = call
        .cmd
        .args
        .iter()
        .find(|a| matches!(a.shape, ArgShape::Brace))?;
    b.arg_text(Some(arg)).map(|s| s.trim().to_string())
}

fn brace_args<'c>(call: &'c Call<'_>) -> impl Iterator<Item = &'c folio_syntax::ast::Arg> {
    call.cmd
        .args
        .iter()
        .filter(|a| matches!(a.shape, ArgShape::Brace))
}

fn new_entry(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let mut args = brace_args(call);
    let Some(label) = args.next().and_then(|a| b.arg_text(Some(a))) else {
        return true;
    };
    let keys = args.next();
    let mut e = Entry {
        ty: "main".into(),
        ..Entry::default()
    };
    for it in keyval::parse(b.arg_pieces(keys)) {
        let v = it.value.unwrap_or_default();
        match it.key.as_str() {
            "name" => e.name = v,
            "description" => e.desc = v,
            "text" => e.text = Some(v),
            "first" => e.first = Some(v),
            "plural" => e.plural = Some(v),
            "firstplural" => e.first_plural = Some(v),
            "symbol" => e.symbol = Some(v),
            "sort" => e.sort = text_of(&v),
            "type" => e.ty = text_of(&v),
            _ => {}
        }
    }
    // \longnewglossaryentry{label}{keys}{description}
    if call.name == "longnewglossaryentry" {
        e.desc = b.arg_pieces(args.next());
    }
    define(b, label.trim(), e, call.name == "provideglossaryentry");
    true
}

fn text_of(v: &Val) -> String {
    v.iter()
        .filter_map(|p| match p {
            Piece::Text(t) => Some(t.as_str()),
            Piece::Opaque(_) => None,
        })
        .collect::<String>()
        .trim()
        .to_string()
}

fn define(b: &mut Builder<'_>, label: &str, mut e: Entry, provide: bool) {
    if b.pkg.gls.entries.contains_key(label) {
        if provide {
            return;
        }
    } else {
        b.pkg.gls.order.push(label.to_string());
    }
    if e.sort.is_empty() {
        // makeindex sorts the name's source (`\TeX` before letters)
        e.sort = b.kv_text(&e.name);
    }
    if e.sort.is_empty() {
        e.sort = label.to_string();
    }
    b.pkg.gls.entries.insert(label.to_string(), e);
}

/// `\newacronym[keys]{label}{short}{long}` (glossaries, long-short style).
fn new_acronym(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let mut args = brace_args(call);
    let Some(label) = args.next().and_then(|a| b.arg_text(Some(a))) else {
        return true;
    };
    let short = b.arg_pieces(args.next());
    let long = b.arg_pieces(args.next());
    let ty = if b.pkg.gls.acronym_list {
        "acronym"
    } else {
        "main"
    };
    let mut e = Entry {
        ty: ty.into(),
        name: short.clone(),
        desc: long.clone(),
        short: Some(short),
        long: Some(long),
        ..Entry::default()
    };
    if let Some(ArgValue::Nodes(_)) = call.cmd.args.first().map(|a| &a.value) {
        if matches!(call.cmd.args[0].shape, ArgShape::Bracket) {
            for it in keyval::parse(b.arg_pieces(call.cmd.args.first())) {
                let v = it.value.unwrap_or_default();
                match it.key.as_str() {
                    "description" => e.desc = v,
                    "shortplural" => e.plural = Some(v),
                    "longplural" => e.first_plural = Some(v),
                    "sort" => e.sort = text_of(&v),
                    _ => {}
                }
            }
        }
    }
    define(b, label.trim(), e, false);
    true
}

/// acronym's `\acro{label}[short]{long}`: defines it, and inside the `acronym`
/// environment also prints its line (an `\item`; see [`acronym_env`]).
fn acro(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let Some(label) = b.arg_text(args.first()) else {
        return true;
    };
    let label = label.trim().to_string();
    let short = match args.get(1).map(|a| &a.value) {
        Some(ArgValue::Nodes(_)) => b.arg_pieces(args.get(1)),
        _ => vec![Piece::Text(label.clone())],
    };
    let long = b.arg_pieces(args.get(2));
    let e = Entry {
        ty: "acronym".into(),
        name: short.clone(),
        desc: long.clone(),
        short: Some(short),
        long: Some(long),
        ..Entry::default()
    };
    define(b, &label, e, false);
    if call.name == "acro" && b.pkg.gls.env_items.is_some() {
        // the line of the list: printed unless `printonlyused` and never used
        if !b.pkg.gls.only_used || referenced(b).iter().any(|l| *l == label) {
            let (s, l) = {
                let e = &b.pkg.gls.entries[&label];
                (e.name.clone(), e.desc.clone())
            };
            let label = b.kv_nodes(&s);
            let body = b.kv_nodes(&l);
            if let Some(items) = &mut b.pkg.gls.env_items {
                items.push(Item {
                    label,
                    explicit: true,
                    body,
                    indent: None,
                });
            }
        }
    }
    true
}

/// The labels the document references (any use command, `\glsadd`), in order; scanned
/// once over the whole tree, so that a list before the uses (front matter) knows them.
fn referenced(b: &mut Builder<'_>) -> Vec<String> {
    if let Some(r) = &b.pkg.gls.referenced {
        return r.clone();
    }
    let ast = b.ast;
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for &root in ast.root_children() {
        ast.walk(root, |id| {
            let NodeKind::Command(c) = ast.kind(id) else {
                return;
            };
            let name = ast.str(c.name);
            if !is_use(name) {
                return;
            }
            let Some(arg) = c.args.iter().find(|a| matches!(a.shape, ArgShape::Brace)) else {
                return;
            };
            if let ArgValue::Nodes(n) = &arg.value {
                if let Some(t) = ast.plain_text(n) {
                    let t = t.trim().to_string();
                    if seen.insert(t.clone()) {
                        out.push(t);
                    }
                }
            }
        });
    }
    b.pkg.gls.referenced = Some(out.clone());
    out
}

/// A command that puts an entry in the printed list (`\glsentry..` do not).
fn is_use(name: &str) -> bool {
    name == "glsadd" || (USES.contains(&name) && !name.to_lowercase().starts_with("glsentry"))
}

/// What one reference command prints.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    /// `\gls`: first use or subsequent, by the flag.
    Auto,
    /// The subsequent (short) form.
    Text,
    /// The first-use form.
    First,
    /// The long form alone.
    Long,
    Name,
    Desc,
    Symbol,
}

fn reference(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let name = call.name;
    let Some(label) = label_of(b, call) else {
        return true;
    };
    if !b.pkg.gls.entries.contains_key(&label) {
        b.warn_once(
            &format!("gls:{label}"),
            call.span,
            format!("glossary entry `{label}` is not defined (SPEC §5.8)"),
        );
        out.push(Node::Text(label));
        return true;
    }
    let lower = name.to_lowercase();
    let star = matches!(
        call.cmd.args.first().map(|a| &a.value),
        Some(ArgValue::Bool(true))
    );
    let (form, plural, marks, index) = match lower.as_str() {
        "gls" => (Form::Auto, false, true, true),
        "glspl" => (Form::Auto, true, true, true),
        "glstext" => (Form::Text, false, false, true),
        "glsplural" => (Form::Text, true, false, true),
        "glsfirst" => (Form::First, false, false, true),
        "glsname" | "glsentryname" => (Form::Name, false, false, lower == "glsname"),
        "glsdesc" | "glsentrydesc" => (Form::Desc, false, false, lower == "glsdesc"),
        "glssymbol" | "glsentrysymbol" => (Form::Symbol, false, false, lower == "glssymbol"),
        "acrshort" | "glsentryshort" => (Form::Text, false, false, lower == "acrshort"),
        "acrshortpl" => (Form::Text, true, false, true),
        "acrlong" | "glsentrylong" => (Form::Long, false, false, lower == "acrlong"),
        "acrlongpl" => (Form::Long, true, false, true),
        "acrfull" => (Form::First, false, false, true),
        "acrfullpl" => (Form::First, true, false, true),
        "glsentrytext" => (Form::Text, false, false, false),
        "glsentryplural" => (Form::Text, true, false, false),
        // acronym package (a star: the use does not count)
        "ac" => (Form::Auto, false, !star, true),
        "acp" => (Form::Auto, true, !star, true),
        "acs" => (Form::Text, false, false, true),
        "acsp" => (Form::Text, true, false, true),
        "acsu" => (Form::Text, false, true, true),
        "acl" => (Form::Long, false, false, true),
        "aclp" => (Form::Long, true, false, true),
        "aclu" => (Form::Long, false, true, true),
        "acf" | "acfi" => (Form::First, false, !star, true),
        "acfp" => (Form::First, true, !star, true),
        // \glslink{label}{text}, \glsdisp{label}{text}
        _ => {
            let text = brace_args(call).nth(1);
            let nodes = b.conv_arg(text);
            if name == "glsdisp" {
                b.pkg.gls.used.insert(label.clone());
            }
            use_anchor(b, &label, out);
            out.push(Node::Group(nodes));
            return true;
        }
    };
    let first = form == Form::Auto && !b.pkg.gls.used.contains(&label);
    if marks {
        b.pkg.gls.used.insert(label.clone());
    }
    let form = match form {
        Form::Auto if first => Form::First,
        Form::Auto => Form::Text,
        f => f,
    };
    let mut nodes = entry_form(b, &label, form, plural);
    if let Some(insert) = call
        .cmd
        .args
        .iter()
        .skip_while(|a| !matches!(a.shape, ArgShape::Brace))
        .skip(1)
        .find(|a| matches!(a.shape, ArgShape::Bracket))
    {
        // \gls{label}[insert]
        nodes.extend(b.conv_arg(Some(insert)));
    }
    if name.starts_with("GLS") {
        nodes = crate::tree::uppercase_nodes(&nodes);
    } else if name.starts_with(|c: char| c.is_ascii_uppercase()) {
        capitalise(&mut nodes);
    }
    if index {
        use_anchor(b, &label, out);
    }
    out.push(Node::Group(nodes));
    true
}

/// The text of an entry in one form.
fn entry_form(b: &mut Builder<'_>, label: &str, form: Form, plural: bool) -> Vec<Node> {
    let e = &b.pkg.gls.entries[label];
    let abbrev = e.short.is_some();
    let pl = |v: &Val| {
        let mut v = v.clone();
        v.push(Piece::Text("s".into()));
        v
    };
    // (pieces, then " (", pieces, ")" when both are given)
    let (main, paren): (Val, Option<Val>) = if abbrev {
        let short = e.short.clone().unwrap_or_default();
        let long = e.long.clone().unwrap_or_default();
        let short = if plural {
            e.plural.clone().unwrap_or_else(|| pl(&short))
        } else {
            short
        };
        let long = if plural {
            e.first_plural.clone().unwrap_or_else(|| pl(&long))
        } else {
            long
        };
        match form {
            Form::First => (long, Some(short)),
            Form::Long => (long, None),
            Form::Desc => (e.desc.clone(), None),
            _ => (short, None),
        }
    } else {
        let text = e.text.clone().unwrap_or_else(|| e.name.clone());
        let v = match form {
            Form::First if plural => e
                .first_plural
                .clone()
                .or_else(|| e.first.as_ref().map(pl))
                .unwrap_or_else(|| e.plural.clone().unwrap_or_else(|| pl(&text))),
            Form::First => e.first.clone().unwrap_or(text),
            Form::Name => e.name.clone(),
            Form::Desc => e.desc.clone(),
            Form::Symbol => e.symbol.clone().unwrap_or_default(),
            _ if plural => e.plural.clone().unwrap_or_else(|| pl(&text)),
            _ => text,
        };
        (v, None)
    };
    let mut nodes = b.kv_nodes(&main);
    if let Some(p) = paren {
        nodes.push(Node::Space);
        nodes.push(Node::Text("(".into()));
        nodes.extend(b.kv_nodes(&p));
        nodes.push(Node::Text(")".into()));
    }
    nodes
}

/// Uppercases the first letter (`\Gls`, `\Ac`).
fn capitalise(nodes: &mut [Node]) {
    match nodes.first_mut() {
        Some(Node::Text(t)) => {
            let mut c = t.chars();
            if let Some(f) = c.next() {
                *t = f.to_uppercase().chain(c).collect();
            }
        }
        Some(Node::Group(g)) => capitalise(g),
        _ => {}
    }
}

/// A label at a use of `label` (its page goes to the printed list).
fn use_anchor(b: &mut Builder<'_>, label: &str, out: &mut Vec<Node>) {
    let g = &mut b.pkg.gls;
    let uses = g.uses.entry(label.to_string()).or_default();
    let key = format!("gls@{label}@{}", uses.len());
    uses.push(key.clone());
    b.bind_label(&key);
    out.push(Node::Label(key));
}

fn glsadd(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    if let Some(label) = label_of(b, call) {
        if b.pkg.gls.entries.contains_key(&label) {
            use_anchor(b, &label, out);
        }
    }
    true
}

fn glsaddall(b: &mut Builder<'_>, _call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    b.pkg.gls.add_all = true;
    true
}

fn reset(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let Some(labels) = label_of(b, call) else {
        return true;
    };
    for label in labels.split(',').map(str::trim) {
        if call.name.contains("unset") || call.name == "acused" {
            b.pkg.gls.used.insert(label.to_string());
        } else {
            b.pkg.gls.used.remove(label);
        }
    }
    true
}

fn reset_all(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let g = &mut b.pkg.gls;
    if call.name.contains("unset") || call.name == "acuseall" {
        g.used = g.order.iter().cloned().collect();
    } else {
        g.used.clear();
    }
    true
}

/// `\printglossary[type=..,title=..,toctitle=..]`, `\printacronyms`, `\printglossaries`.
fn print(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let opts = match call.cmd.args.first() {
        Some(a) if matches!(a.shape, ArgShape::Bracket) => b.arg_src(Some(a)).unwrap_or_default(),
        _ => String::new(),
    };
    let mut ty = None;
    let mut title = None;
    for (k, v) in keyval::pairs(&opts) {
        match k.as_str() {
            "type" => ty = Some(v),
            "title" => title = Some(v),
            _ => {}
        }
    }
    let types: Vec<String> = if call.name.ends_with("glossaries") {
        let mut t = vec!["main".to_string()];
        if b.pkg
            .gls
            .order
            .iter()
            .any(|l| b.pkg.gls.entries[l].ty == "acronym")
        {
            t.push("acronym".into());
        }
        t
    } else if call.name == "printacronyms" {
        vec!["acronym".into()]
    } else {
        vec![ty.unwrap_or_else(|| "main".into())]
    };
    for t in types {
        print_list(b, &t, title.clone(), out);
    }
    true
}

fn print_list(b: &mut Builder<'_>, ty: &str, title: Option<String>, out: &mut Vec<Node>) {
    let refs = referenced(b);
    let g = &b.pkg.gls;
    let mut labels: Vec<String> = if g.add_all {
        g.order.clone()
    } else if g.sort == Sort::Use {
        refs.clone()
    } else {
        let used: HashSet<&String> = refs.iter().collect();
        g.order
            .iter()
            .filter(|l| used.contains(l))
            .cloned()
            .collect()
    };
    labels.retain(|l| g.entries.get(l).is_some_and(|e| e.ty == ty));
    if g.sort == Sort::Standard {
        labels.sort_by_cached_key(|l| g.entries[l].sort.to_lowercase());
    }
    let toc = g.toc;
    if labels.is_empty() {
        return;
    }
    let default = if ty == "acronym" {
        "Acronyms"
    } else {
        "Glossary"
    };
    let macro_name = if ty == "acronym" {
        "acronymname"
    } else {
        "glossaryname"
    };
    let title = title
        .or_else(|| b.settings.names.get(macro_name).cloned())
        .unwrap_or_else(|| default.into());
    let title_nodes = vec![Node::Text(title.clone())];
    let level = i32::from(!b.class.has_chapters());
    let anchor = b.new_anchor();
    if toc {
        b.toc.push(crate::tree::TocEntry {
            list: crate::tree::ListOf::Contents,
            level,
            number: String::new(),
            title: title_nodes.clone(),
            plain: title.clone(),
            anchor: anchor.clone(),
        });
    }
    out.push(Node::Heading(Box::new(crate::tree::Heading {
        level,
        number: None,
        title: title_nodes,
        mark: title,
        anchor,
        appendix: false,
        star: false,
    })));
    let post_dot = !b.pkg.gls.no_post_dot;
    let numbers = !b.pkg.gls.no_number_list;
    let mut items = Vec::new();
    for l in labels {
        let (name, desc) = {
            let e = &b.pkg.gls.entries[&l];
            (e.name.clone(), e.desc.clone())
        };
        let label = b.kv_nodes(&name);
        let mut body = b.kv_nodes(&desc);
        if post_dot {
            body.push(Node::Text(".".into()));
        }
        let keys = b.pkg.gls.uses.get(&l).cloned().unwrap_or_default();
        if numbers && !keys.is_empty() {
            b.settings.page_reads = true;
            body.push(Node::Space);
            body.push(Node::Ref {
                kind: RefKind::PageRef,
                keys,
                text: None,
            });
        }
        items.push(Item {
            label,
            explicit: true,
            body,
            indent: None,
        });
    }
    out.push(description(b, items));
}

fn description(b: &Builder<'_>, items: Vec<Item>) -> Node {
    Node::List {
        kind: ListKind::Description,
        depth: (b.list_depth[2] + 1, b.list_depth[3] + 1),
        items,
        opts: Box::new(ListOpts::default()),
    }
}

/// acronym's `acronym` environment: the list of the `\acro` definitions in it.
fn acronym_env(b: &mut Builder<'_>, e: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    let saved = b.pkg.gls.env_items.replace(Vec::new());
    let mut body = Vec::new();
    b.list(&e.env.body, &mut body);
    let items = std::mem::replace(&mut b.pkg.gls.env_items, saved).unwrap_or_default();
    if !items.is_empty() {
        out.push(description(b, items));
    }
    true
}
