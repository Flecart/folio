//! The front matter of `amsart` and `amsproc` (SPEC §5.7): `\title`, one `\author`
//! per author, `\address`/`\curraddr`/`\email`/`\urladdr` (set at the end of the
//! document), `\subjclass`, `\keywords`, `\dedicatory`, `\thanks` and `\date` (unmarked
//! footnotes on the first page), the `abstract` (kept for `\maketitle` when it comes
//! first) and `\maketitle` itself, lowered to tree nodes as amsart.cls's `\@maketitle`
//! sets them: the title bold, uppercased and centred on a 14pt `\baselineskip`, the
//! authors uppercased in `\footnotesize`, the abstract `\small` between 3pc margins with
//! a run-in small-caps *Abstract.*, the running heads the uppercased short authors and
//! title. The class layout (geometry, headings) is `bookclass/mod.rs` (family `Ams`,
//! base `amsart`). Not modelled: `\contrib`, `\translator`, the copyright insert of
//! journal styles, the first page's 42pt `\topskip` (a 30pt `\vspace*` stands in).

use super::{Call, EnvCall, Module};
use crate::build::Builder;
use crate::tree::{EnvKind, Family, FontDecl, LengthExpr, Node, ParDecl, Series, Shape, Size};
use folio_syntax::ast::ArgValue;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["amsart", "amsproc"],
    commands: &[
        (&["address", "curraddr", "email", "urladdr"], address),
        (&["subjclass", "keywords", "dedicatory"], front_matter),
        (&["author"], author),
        (&["title"], title),
        (&["maketitle"], maketitle),
    ],
    environments: &[(&["abstract"], abstract_env)],
    ..Module::EMPTY
};

/// One address-block entry: the command, its optional author name, the text.
type Address = (&'static str, Vec<Node>, Vec<Node>);

/// The front matter collected before `\maketitle`.
#[derive(Debug, Default)]
struct AmsState {
    addresses: Vec<Address>,
    /// `\subjclass[edition]{..}`: the edition and the text.
    subjclass: Option<(String, Vec<Node>)>,
    keywords: Option<Vec<Node>>,
    dedicatory: Option<Vec<Node>>,
    /// `\title[short]`.
    short_title: Option<String>,
    /// An `abstract` before `\maketitle`.
    abstract_box: Option<Vec<Node>>,
    /// `\maketitle` was given.
    made: bool,
    /// `\author` was given (the first one replaces the kernel's default).
    authors: bool,
}

/// The module's state (ADR-0016 typed state).
fn st<'b>(b: &'b mut Builder<'_>) -> &'b mut AmsState {
    super::api::state::<AmsState>(b)
}

/// The document is an AMS article (`amsart`, `amsproc`).
fn is_ams(b: &Builder<'_>) -> bool {
    b.class.name == "amsart"
}

fn arg_nodes(b: &mut Builder<'_>, call: &Call<'_>) -> Vec<Node> {
    let arg = call
        .cmd
        .args
        .iter()
        .rev()
        .find(|x| matches!(x.value, ArgValue::Nodes(_)));
    b.conv_arg(arg)
}

/// `\address[name]{text}` and its relatives: kept for the end of the document.
fn address(b: &mut Builder<'_>, call: &Call<'_>, _: &mut Vec<Node>) -> bool {
    if !is_ams(b) {
        return false;
    }
    let a = &call.cmd.args;
    let name = if a.len() > 1 {
        b.conv_arg(a.first())
    } else {
        Vec::new()
    };
    let text = b.conv_arg(a.last());
    if blank(&text) {
        // keep: amsart's \@ifnotempty (an empty \address prints nothing either)
        return true;
    }
    let kind = match call.name {
        "curraddr" => "curraddr",
        "email" => "email",
        "urladdr" => "urladdr",
        _ => "address",
    };
    st(b).addresses.push((kind, name, text));
    true
}

fn front_matter(b: &mut Builder<'_>, call: &Call<'_>, _: &mut Vec<Node>) -> bool {
    if !is_ams(b) {
        return false;
    }
    let text = arg_nodes(b, call);
    match call.name {
        "subjclass" => {
            let a = &call.cmd.args;
            let ed = if a.len() > 1 {
                b.arg_text(a.first()).map(|s| s.trim().to_string())
            } else {
                None
            }
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "2020".into());
            st(b).subjclass = Some((ed, text));
        }
        "keywords" => st(b).keywords = Some(text).filter(|t| !blank(t)),
        _ => st(b).dedicatory = Some(text).filter(|t| !blank(t)),
    }
    true
}

/// amsart: each `\author` adds one author.
fn author(b: &mut Builder<'_>, call: &Call<'_>, _: &mut Vec<Node>) -> bool {
    if !is_ams(b) {
        return false;
    }
    let nodes = arg_nodes(b, call);
    if !st(b).authors {
        b.title.authors.clear();
        st(b).authors = true;
    }
    if !blank(&nodes) {
        b.title.authors.push(nodes);
    }
    true
}

/// Nothing but spaces (`\author{}` in a template).
fn blank(v: &[Node]) -> bool {
    v.iter().all(|n| match n {
        Node::Space | Node::ParBreak => true,
        Node::Group(g) => blank(g),
        _ => false,
    })
}

/// `\title[short]{long}`: the short title is the running head; the kernel sets the rest.
fn title(b: &mut Builder<'_>, call: &Call<'_>, _: &mut Vec<Node>) -> bool {
    if is_ams(b) {
        let a = &call.cmd.args;
        if a.len() > 1 {
            let short = b.conv_arg(a.first());
            let short = crate::tree::plain_text(&short).trim().to_string();
            st(b).short_title = Some(short).filter(|s| !s.is_empty());
        }
    }
    false
}

/// `abstract`: `\small`, 3pc margins, a run-in `Abstract.`; held for `\maketitle` when
/// it comes first, as amsart's `\abstractbox`.
fn abstract_env(b: &mut Builder<'_>, call: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    if !is_ams(b) {
        return false;
    }
    let mut body = Vec::new();
    b.list(&call.env.body, &mut body);
    while matches!(body.first(), Some(Node::Space | Node::ParBreak)) {
        body.remove(0);
    }
    let mut inner = vec![
        Node::NoIndent,
        Node::Group(vec![
            Node::Font(FontDecl::Shape(Shape::SmallCaps)),
            Node::Text("Abstract.".into()),
        ]),
        Node::Space,
    ];
    inner.extend(body);
    let block = vec![Node::Group(vec![
        Node::Font(FontDecl::Size(Size::Small)),
        Node::SetLength {
            name: "leftmargini".into(),
            value: LengthExpr("3pc".into()),
            add: false,
        },
        Node::Env {
            kind: EnvKind::Quotation,
            body: inner,
        },
    ])];
    if st(b).made {
        out.extend(block);
    } else {
        st(b).abstract_box = Some(block);
    }
    true
}

/// Text nodes uppercased (`\uppercasenonmath`: formulas keep their case).
fn upper(nodes: &[Node]) -> Vec<Node> {
    nodes
        .iter()
        .map(|n| match n {
            Node::Text(s) => Node::Text(s.to_uppercase()),
            Node::Group(g) => Node::Group(upper(g)),
            Node::LineBreak { .. } => Node::Space,
            other => other.clone(),
        })
        .collect()
}

/// `A, B, and C` (amsart's `\andify`): two authors are joined by ` and `.
fn andify(authors: &[Vec<Node>]) -> Vec<Node> {
    let mut v = Vec::new();
    let n = authors.len();
    for (i, a) in authors.iter().enumerate() {
        if i > 0 {
            match (n, i == n - 1) {
                (2, _) => v.extend([Node::Space, Node::Text("and".into()), Node::Tie]),
                (_, true) => v.extend([
                    Node::Text(",".into()),
                    Node::Space,
                    Node::Text("and".into()),
                    Node::Tie,
                ]),
                _ => v.extend([Node::Text(",".into()), Node::Space]),
            }
        }
        let mut a = a.clone();
        while matches!(a.last(), Some(Node::Space)) {
            a.pop();
        }
        v.extend(a);
    }
    v
}

/// `text.` unless it ends with punctuation (`\@addpunct.`).
fn punct(mut v: Vec<Node>) -> Vec<Node> {
    while matches!(v.last(), Some(Node::ParBreak)) {
        v.pop();
    }
    let ends = crate::tree::plain_text(&v)
        .trim_end()
        .ends_with(['.', '?', '!']);
    if !ends {
        v.push(Node::Text(".".into()));
    }
    v
}

fn italic(s: &str) -> Node {
    Node::Group(vec![
        Node::Font(FontDecl::Shape(Shape::Italic)),
        Node::Text(s.into()),
    ])
}

fn vskip(len: &str) -> Node {
    Node::VSkip {
        len: LengthExpr(len.into()),
        add: false,
    }
}

/// An unmarked footnote of the first page (`\@adminfootnotes`).
fn admin_note(body: Vec<Node>) -> Node {
    Node::Footnote {
        mark: String::new(),
        body,
        minipage: false,
    }
}

/// amsart.cls's `\maketitle`.
fn maketitle(b: &mut Builder<'_>, _call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    if !is_ams(b) {
        return false;
    }
    let t = b.title.clone();
    let st = st(b);
    st.made = true;
    // keep: running heads: the uppercased authors (even pages) and short title (odd pages)
    let short = st
        .short_title
        .clone()
        .unwrap_or_else(|| crate::tree::plain_text(t.title.as_deref().unwrap_or_default()));
    let authors_text = crate::tree::plain_text(&andify(&t.authors));
    out.push(Node::Mark {
        left: Some(authors_text.to_uppercase()),
        right: short.to_uppercase(),
    });
    out.push(Node::PageStyle {
        style: "plain".into(),
        this_page: true,
    });
    // keep: \@adminfootnotes: date, subject classes, keywords, thanks
    let mut notes = Vec::new();
    if let Some(d) = t.date.as_ref().filter(|d| !blank(d)) {
        let mut v = vec![italic("Date"), Node::Text(":".into()), Node::Space];
        v.extend(d.iter().cloned());
        notes.push(admin_note(punct(v)));
    }
    if let Some((ed, s)) = &st.subjclass {
        let mut v = vec![
            Node::Group(vec![
                Node::Font(FontDecl::Shape(Shape::Upright)),
                Node::Text(ed.clone()),
            ]),
            Node::Space,
        ];
        v.push(italic("Mathematics Subject Classification."));
        v.push(Node::Kern(LengthExpr("0.5em".into())));
        v.extend(s.iter().cloned());
        notes.push(admin_note(punct(v)));
    }
    if let Some(k) = &st.keywords {
        let mut v = vec![
            italic("Key words and phrases."),
            Node::Kern(LengthExpr("0.5em".into())),
        ];
        v.extend(k.iter().cloned());
        notes.push(admin_note(punct(v)));
    }
    for th in t.thanks.iter().filter(|t| !blank(t)) {
        notes.push(admin_note(punct(th.clone())));
    }
    // keep: the title: \begin{center}\baselineskip14pt\bfseries ..\end{center}, below the
    // first page's 42pt \topskip
    out.push(Node::ParBreak);
    out.push(Node::VSpace {
        len: LengthExpr("30pt".into()),
        star: true,
    });
    let mut title = vec![
        Node::Font(FontDecl::Series(Series::Bold)),
        Node::SetLength {
            name: "baselineskip".into(),
            value: LengthExpr("14pt".into()),
            add: false,
        },
    ];
    title.extend(upper(t.title.as_deref().unwrap_or_default()));
    title.extend(notes);
    out.push(Node::Env {
        kind: EnvKind::Center,
        body: title,
    });
    // keep: the authors: \footnotesize, centred, uppercased, \@topsep 30pt less a line
    if !t.authors.is_empty() {
        out.push(vskip("8pt"));
        out.push(Node::Group(vec![
            Node::Par(ParDecl::Centering),
            Node::NoIndent,
            Node::Font(FontDecl::Size(Size::Footnote)),
            Node::Group(upper(&andify(&t.authors))),
            Node::ParBreak,
        ]));
    }
    if let Some(d) = st.dedicatory.take() {
        out.push(vskip("6pt"));
        let mut v = vec![
            Node::Par(ParDecl::Centering),
            Node::NoIndent,
            Node::Font(FontDecl::Size(Size::Footnote)),
            Node::Font(FontDecl::Shape(Shape::Italic)),
        ];
        v.extend(d);
        v.push(Node::ParBreak);
        out.push(Node::Group(v));
    }
    if let Some(a) = st.abstract_box.take() {
        out.push(vskip("8pt"));
        out.extend(a);
    }
    // keep: \dimen@ 34pt less a \baselineskip
    out.push(vskip("22pt"));
    out.push(Node::NoIndent);
    true
}

/// The address block at the end of the document (`\enddoc@text`): `\footnotesize`,
/// each address indented after a `\bigskip`, the address in small capitals, `(name)`
/// before it, `\\` read as `, `; then *Current address*, *Email address*, *URL*.
pub(crate) fn end_document(b: &mut Builder<'_>, out: &mut Vec<Node>) {
    if !is_ams(b) || st(b).addresses.is_empty() {
        return;
    }
    let lines = |v: &[Node]| -> Vec<Node> {
        v.iter()
            .flat_map(|n| match n {
                Node::LineBreak { .. } => vec![Node::Text(",".into()), Node::Space],
                other => vec![other.clone()],
            })
            .collect()
    };
    let mut block = vec![Node::Font(FontDecl::Size(Size::Footnote))];
    for (kind, name, text) in std::mem::take(&mut st(b).addresses) {
        let text = lines(&text);
        if kind == "address" {
            block.push(Node::ParBreak);
            block.push(Node::VSkip {
                len: LengthExpr("\\bigskipamount".into()),
                add: true,
            });
            block.push(Node::Indent);
            if !name.is_empty() {
                block.push(Node::Text("(".into()));
                block.extend(name);
                block.extend([Node::Text(")".into()), Node::Space]);
            }
            let mut g = vec![Node::Font(FontDecl::Shape(Shape::SmallCaps))];
            g.extend(text);
            block.push(Node::Group(g));
        } else {
            let label = match kind {
                "curraddr" => "Current address",
                "email" => "Email address",
                _ => "URL",
            };
            block.push(Node::ParBreak);
            block.push(Node::Indent);
            block.push(italic(label));
            if !name.is_empty() {
                block.extend([Node::Text(",".into()), Node::Space]);
                block.extend(name);
            }
            block.extend([Node::Text(":".into()), Node::Space]);
            let mut g = Vec::new();
            if kind != "curraddr" {
                g.push(Node::Font(FontDecl::Family(Family::Mono)));
            }
            g.extend(text);
            block.push(Node::Group(g));
        }
    }
    block.push(Node::ParBreak);
    out.push(Node::ParBreak);
    out.push(Node::Group(block));
}
