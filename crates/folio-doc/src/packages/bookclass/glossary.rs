//! memoir's own glossary (SPEC §5.7 "memoir glossary"): `\makeglossary`,
//! `\glossary[file](key){term}{desc}`, `\printglossary[file]`, with no makeindex run:
//! folio sorts and prints the entries itself, as makeindex with memoir's style would.
//!
//! An entry is identified by its sort key (`(key)`, else the term's source) and its
//! term and description; uses with the same identity share one printed item with a
//! list of pages. The items are sorted by key (letters ignoring case, as makeindex), in
//! letter groups (all non-letters first) separated by `\glossaryspace`. `theglossary`
//! is an unnumbered chapter titled `\glossaryname` (in the contents unless
//! `\noglossaryintoc`), `\parindent` 0 and `\parskip` 0pt plus .3pt. Each item is
//! `\glossitem{term}{desc}{ref}{pages}`: memoir's `#1 #2 #3 #4\par`, or, when the
//! document's `\glossitem` uses `\dotfill` (the memoir manual's), term, description,
//! dots and the pages right-aligned in a 2em box (D-080).
//!
//! Not the glossaries package (`packages/glossaries.rs`), which takes over these
//! names when it is loaded. Entry points: the handlers below, listed in the bookclass
//! `MODULE`; state `MemGlossary` (api `state`).

use crate::build::Builder;
use crate::packages::api::state;
use crate::packages::Call;
use crate::tree::{BoxKind, ClassFamily, Heading, IfNarrower, LengthExpr, Node, RefKind, TocEntry};
use folio_syntax::ast::{ArgShape, ArgValue};

/// The commands of memoir's glossary that this file serves.
pub(crate) const COMMANDS: &[&str] = &[
    "makeglossary",
    "glossary",
    "printglossary",
    "changeglossactual",
    "changeglossref",
    "changeglossnum",
    "changeglossnumformat",
    "glossaryintoc",
    "noglossaryintoc",
    "onecolglossary",
    "twocolglossary",
];

/// One printed item: the uses with the same key, term and description.
struct Item {
    key: String,
    term: Vec<Node>,
    desc: Vec<Node>,
    labels: Vec<String>,
}

/// The glossary of a memoir document.
#[derive(Default)]
pub(crate) struct MemGlossary {
    /// `\makeglossary` was given (memoir writes nothing without it).
    active: bool,
    /// `\noglossaryintoc`
    no_toc: bool,
    /// Items in first-use order, and their index by (key, term source, desc source).
    items: Vec<Item>,
    ids: std::collections::HashMap<(String, String, String), usize>,
}

/// `true` when memoir's glossary owns `\glossary`.. in this document.
fn owns(b: &Builder<'_>) -> bool {
    b.class.family == ClassFamily::Memoir && !b.settings.packages.contains_key("glossaries")
}

/// The handler of [`COMMANDS`].
pub(crate) fn command(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    if !owns(b) {
        return false;
    }
    match call.name {
        "makeglossary" => state::<MemGlossary>(b).active = true,
        "noglossaryintoc" => state::<MemGlossary>(b).no_toc = true,
        "glossaryintoc" => state::<MemGlossary>(b).no_toc = false,
        "glossary" => glossary(b, call, out),
        "printglossary" => print(b, out),
        _ => {}
    }
    true
}

/// `\glossary[file](key){term}{desc}` (signature `o d() m m`).
fn glossary(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) {
    if !state::<MemGlossary>(b).active {
        return;
    }
    let args = &call.cmd.args;
    let braces: Vec<_> = args.iter().filter(|a| a.shape == ArgShape::Brace).collect();
    let (Some(term), desc) = (braces.first().copied(), braces.get(1).copied()) else {
        return;
    };
    let key = args
        .iter()
        .find(|a| a.shape == ArgShape::Delimited('(', ')') && !matches!(a.value, ArgValue::Absent))
        .and_then(|a| b.arg_src(Some(a)))
        .filter(|k| !k.is_empty());
    let term_src = b.arg_src(Some(term)).unwrap_or_default();
    let desc_src = b.arg_src(desc).unwrap_or_default();
    let key = key.unwrap_or_else(|| term_src.clone());
    let id = (key.clone(), term_src, desc_src);
    let g = state::<MemGlossary>(b);
    let next = g.items.len();
    let n = *g.ids.entry(id).or_insert(next);
    if n == next {
        g.items.push(Item {
            key,
            term: Vec::new(),
            desc: Vec::new(),
            labels: Vec::new(),
        });
    }
    let label = format!("memglo@{n}@{}", g.items[n].labels.len());
    g.items[n].labels.push(label.clone());
    if g.items[n].labels.len() == 1 {
        let t = b.conv_arg(Some(term));
        let d = b.conv_arg(desc);
        let g = state::<MemGlossary>(b);
        g.items[n].term = t;
        g.items[n].desc = d;
    }
    b.bind_label(&label);
    out.push(Node::Label(label));
}

/// makeindex's order: non-letters first (by character), then letters ignoring case.
fn sort_key(key: &str) -> (u8, String, String) {
    let first = key.chars().next().unwrap_or(' ');
    let group = u8::from(first.is_ascii_alphabetic());
    (group, key.to_lowercase(), key.to_string())
}

/// The letter group of a key: `None` for the non-letters.
fn group_of(key: &str) -> Option<char> {
    key.chars()
        .next()
        .filter(char::is_ascii_alphabetic)
        .map(|c| c.to_ascii_lowercase())
}

/// `true` when the document's `\glossitem` sets the pages after dots (`\dotfill`).
fn dotted_items(b: &Builder<'_>) -> bool {
    b.settings
        .names
        .get("glossitem")
        .is_some_and(|body| body.contains("\\dotfill"))
}

/// `\printglossary`: `theglossary` with the sorted items.
fn print(b: &mut Builder<'_>, out: &mut Vec<Node>) {
    let dotted = dotted_items(b);
    let g = state::<MemGlossary>(b);
    let no_toc = g.no_toc;
    let mut items = std::mem::take(&mut g.items);
    g.ids.clear();
    if items.is_empty() {
        return;
    }
    items.sort_by_cached_key(|it| sort_key(&it.key));
    let title = b
        .settings
        .names
        .get("glossaryname")
        .cloned()
        .unwrap_or_else(|| "Glossary".into());
    let title_nodes = vec![Node::Text(title.clone())];
    let anchor = b.new_anchor();
    if !no_toc {
        b.toc.push(TocEntry {
            list: crate::tree::ListOf::Contents,
            level: 0,
            number: String::new(),
            title: title_nodes.clone(),
            plain: title.clone(),
            anchor: anchor.clone(),
        });
    }
    out.push(Node::Heading(Box::new(Heading {
        level: 0,
        number: None,
        title: title_nodes,
        mark: title,
        anchor,
        appendix: false,
        star: false,
    })));
    // keep: the chapter starts in the body's justified upright text (a group left open by
    // unsupported class-code macros must not reach the list)
    let mut body = vec![
        Node::Par(crate::tree::ParDecl::Justified),
        Node::Font(crate::tree::FontDecl::Normal),
        Node::SetLength {
            name: "parindent".into(),
            value: LengthExpr("0pt".into()),
            add: false,
        },
        Node::SetLength {
            name: "parskip".into(),
            value: LengthExpr("0pt plus .3pt".into()),
            add: false,
        },
    ];
    // keep: \begintheglossaryhook (the memoir manual's is `\small`)
    if let Some(hook) = b.settings.names.get("begintheglossaryhook").cloned() {
        body.extend(b.label_nodes(&hook));
    }
    let mut last: Option<Option<char>> = None;
    for it in items {
        let grp = group_of(&it.key);
        if last.is_some_and(|l| l != grp) {
            // keep: \glossaryspace: \par \vskip 1.0\onelineskip plus 5pt minus 3pt
            body.push(Node::VSpace {
                len: LengthExpr("1\\baselineskip plus 5pt minus 3pt".into()),
                star: false,
            });
        }
        last = Some(grp);
        b.settings.page_reads = true;
        let pages = Node::Ref {
            kind: RefKind::PageRef,
            keys: it.labels,
            text: None,
        };
        body.push(Node::NoIndent);
        let term = Node::Group(it.term);
        let desc = Node::Group(it.desc);
        if dotted {
            // keep: \par\hangindent 2em \sbox\@tempboxa{#1 \space #2 #3 \makebox[2em]{#4}}
            // \ifdim\wd\@tempboxa<0.8\linewidth #1 \space #2 #3 \dotfill
            // \makebox[2em][r]{#4}\else #1 \dotfill \makebox[2em][r]{#4}\\ #2 #3\fi
            let boxed = |pos| Node::Box {
                kind: BoxKind::Make {
                    width: Some(LengthExpr("2em".into())),
                    pos,
                },
                body: vec![pages.clone()],
            };
            body.push(Node::HangIndent(LengthExpr("2em".into())));
            let lead = vec![term.clone(), Node::Space, desc.clone(), Node::Space];
            let mut probe = lead.clone();
            probe.push(boxed('c'));
            let mut narrow = lead;
            narrow.extend([Node::HFill(2), boxed('r')]);
            let wide = vec![
                term,
                Node::Space,
                Node::HFill(2),
                boxed('r'),
                Node::LineBreak {
                    space: None,
                    star: false,
                },
                desc,
            ];
            body.push(Node::IfNarrower(Box::new(IfNarrower {
                probe,
                max: LengthExpr("0.8\\linewidth".into()),
                narrow,
                wide,
            })));
        } else {
            // keep: memoir's \glossitem: #1 #2 #3 #4\par
            body.extend([term, Node::Space, desc, Node::Space, pages]);
        }
        body.push(Node::ParBreak);
    }
    out.push(Node::Group(body));
}

#[cfg(test)]
mod tests {
    use crate::testing::compile;

    // SPEC §5.7 "memoir glossary"
    #[test]
    fn s5_7_memoir_glossary_sorted_with_pages() {
        let c = compile(
            "\\documentclass{memoir}\\makeglossary\\begin{document}\
             x\\glossary(zeta){Zeta}{Last.}\\glossary(alpha){Alpha}{First.}\
             \\newpage y\\glossary(alpha){Alpha}{First.}\\printglossary\\end{document}",
        );
        let Some(t) = c.text() else { return };
        let a = t.find("Alpha First. 1, 2").expect("alpha with both pages");
        let z = t.find("Zeta Last. 1").expect("zeta");
        assert!(a < z, "{t}");
        assert!(t.contains("Glossary"), "{t}");
    }

    // SPEC §5.7 "memoir glossary": nothing is written without \makeglossary
    #[test]
    fn s5_7_memoir_glossary_needs_makeglossary() {
        let c = compile(
            "\\documentclass{memoir}\\begin{document}x\\glossary{Alpha}{First.}\
             \\printglossary\\end{document}",
        );
        assert!(!c.plain().contains("First"), "{}", c.plain());
    }
}
