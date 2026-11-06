//! The title-block commands of the native conference and journal class modules
//! (SPEC §5.7, `classes.rs`): `IEEEtran`, acmart, llncs, elsarticle and revtex. They fill
//! the title data the class's `ClassStyle` typesets (`typeset/titles.rs`).

use super::{Call, EnvCall, Module};
use crate::build::Builder;
use crate::tree::{FontDecl, Node, Series, Shape, Size};
use folio_syntax::ast::ArgValue;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &[
        "IEEEtran",
        "ieeeconf",
        "ieeecolor",
        "acmart",
        "aamas",
        "llncs",
        "elsarticle",
        "revtex4-2",
    ],
    commands: &[
        (
            &["institute", "address", "affiliation", "altaffiliation"],
            affiliation,
        ),
        (
            &[
                "institution",
                "department",
                "streetaddress",
                "city",
                "state",
                "postcode",
                "country",
            ],
            address_line,
        ),
        (&["IEEEauthorblockN", "IEEEauthorblockA"], ieee_author_block),
        (&["keywords"], keywords),
        (
            &[
                "email",
                "orcid",
                "orcidID",
                "inst",
                "ead",
                "homepage",
                "ccsdesc",
                "settopmatter",
                "setcopyright",
                "acmConference",
                "acmBooktitle",
                "acmDOI",
                "acmISBN",
                "acmPrice",
                "acmYear",
                "copyrightyear",
                "acmJournal",
                "acmVolume",
                "acmNumber",
                "acmArticle",
                "acmMonth",
                "acmSubmissionID",
                "received",
                "Description",
                "titlerunning",
                "authorrunning",
                "journal",
                "tnoteref",
                "fnref",
                "corref",
                "cortext",
                "fntext",
                "tnotetext",
                "authornote",
                "authornotemark",
                "pacs",
                "preprint",
                "noaffiliation",
                "IEEEoverridecommandlockouts",
                "IEEEpeerreviewmaketitle",
                "IEEEmembership",
                "authorsaddresses",
                "shortauthors",
                "citestyle",
                "acmBadge",
            ],
            metadata,
        ),
        (&["author"], one_author),
    ],
    environments: &[
        (&["IEEEkeywords", "keyword"], keywords_env),
        (&["CCSXML"], ccsxml),
        (&["frontmatter"], frontmatter),
    ],
    ..Module::EMPTY
};

/// `\institute`, `\address`, `\affiliation`: an affiliation of the last author.
fn affiliation(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let c = call.cmd;
    let name = call.name;
    let arg = c
        .args
        .iter()
        .rev()
        .find(|x| matches!(x.value, ArgValue::Nodes(_)));
    let nodes = b.conv_arg(arg);
    let who = if name == "institute" {
        usize::MAX
    } else {
        b.title.authors.len().saturating_sub(1)
    };
    b.title.affils.push((who, nodes));
    true
}

/// acmart's address parts: one line each.
fn address_line(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let c = call.cmd;
    out.extend(b.conv_arg(c.args.last()));
    out.push(Node::LineBreak {
        space: None,
        star: false,
    });
    true
}

fn ieee_author_block(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    let name = call.name;
    let body = b.conv_arg(a(0));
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
    true
}

fn keywords(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    if b.settings.class_style.module.is_none() {
        return false;
    }
    b.title.keywords = Some(b.conv_arg(a(0)));
    true
}

/// Metadata of the class modules, accepted without output (`\inst` and `\acmSubmissionID` excepted).
fn metadata(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    let name = call.name;
    if b.settings.class_style.module.is_none() {
        return false;
    }
    if name == "inst" {
        let t = b.conv_arg(a(0));
        out.push(Node::Group(t));
    }
    if name == "acmSubmissionID" {
        let id = b.arg_text(a(0)).unwrap_or_default();
        b.settings.names.insert("@acmSubmissionID".into(), id);
    }
    true
}

/// One `\author` per author (acmart, revtex, elsarticle).
fn one_author(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    if !(matches!(
        b.settings.class_style.title,
        crate::classes::TitleKind::Acm
            | crate::classes::TitleKind::Revtex
            | crate::classes::TitleKind::Els
    )) {
        return false;
    }
    // one \author per author (acmart, revtex, elsarticle)
    let nodes = b.conv_arg(a(1));
    b.title.authors.push(nodes);
    true
}

fn keywords_env(b: &mut Builder<'_>, call: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    let e = call.env;
    let mut body = Vec::new();
    b.list(&e.body, &mut body);
    if b.settings.class_style.abstract_kind == crate::classes::AbstractKind::InTitle {
        b.title.keywords = Some(body);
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
    true
}

fn ccsxml(_b: &mut Builder<'_>, _call: &EnvCall<'_>, _out: &mut Vec<Node>) -> bool {
    true
}

/// elsarticle: the title block is set at the end of the front matter.
fn frontmatter(b: &mut Builder<'_>, call: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    let e = call.env;
    // elsarticle: the title block is set at the end of the front matter
    let mut body = Vec::new();
    b.list(&e.body, &mut body);
    out.extend(body);
    out.push(Node::TitleBlock(Box::new(b.title.clone())));
    true
}
