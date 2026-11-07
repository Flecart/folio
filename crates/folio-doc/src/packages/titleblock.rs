//! The title-block commands of the native conference and journal class modules
//! (SPEC §5.7, `classes.rs`): `IEEEtran`, acmart, llncs, elsarticle and revtex. They fill
//! the title data the class's `ClassStyle` typesets (`typeset/titles.rs`); also
//! elsarticle's `graphicalabstract`/`highlights` pages and key-value `\affiliation`,
//! `\journal`, `IEEEtran`'s `\IEEEPARstart` and `\IEEEmembership`, `\IEEEauthorrefmark`,
//! `\IEEEtitleabstractindextext` and its `\appendices` heads; revtex's front-matter notes
//! (`\thanks`, `\altaffiliation`, `\email`, `\homepage` as footnotes) and
//! `\collaboration`; acmart's `teaserfigure`, and the metadata its journal formats print
//! (`TitleData::acm`: the `\addresses` list, `\ccsdesc`, `\setcopyright`, the journal and
//! conference data, `\authorsaddresses`, `\settopmatter`; set by `typeset/acmtitle.rs`). amsart's front matter is `amsart.rs`.

use super::{Call, EnvCall, Module};
use crate::build::Builder;
use crate::tree::{BoxKind, FontDecl, Node, Series, Shape, Size};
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
            &[
                "thanks",
                "altaffiliation",
                "email",
                "homepage",
                "collaboration",
            ],
            revtex_note,
        ),
        (&["institute", "address", "affiliation"], affiliation),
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
        (&["IEEEPARstart"], ieee_parstart),
        (&["appendices", "section"], ieee_appendices),
        (
            &[
                "IEEEtitleabstractindextext",
                "IEEEdisplaynontitleabstractindextext",
                "IEEEauthorrefmark",
            ],
            ieee_title_text,
        ),
        (&["keywords"], keywords),
        (
            &[
                "orcid",
                "orcidID",
                "inst",
                "ead",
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
                "onecolumngrid",
                "twocolumngrid",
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
        (&["highlights", "graphicalabstract"], els_page),
        (&["teaserfigure"], teaser),
    ],
    ..Module::EMPTY
};

/// revtex's front-matter notes (SPEC §5.7): `\thanks` (after `\title`: the title's),
/// `\altaffiliation[pre]{..}`, `\email[pre]{..}` and `\homepage[pre]{..}` are footnotes
/// of the last author, marked `*`, `†`, `‡`.. in the order given (the mark after the
/// name, the text at the foot of the first column); `\collaboration{..}` closes the
/// group of the authors given before it.
fn revtex_note(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    if b.settings.class_style.title != crate::classes::TitleKind::Revtex {
        // the other classes: an affiliation, or metadata (acmart's email line)
        return match call.name {
            "altaffiliation" => affiliation(b, call, out),
            "email" | "homepage" => metadata(b, call, out),
            _ => false,
        };
    }
    let args = &call.cmd.args;
    let body = b.conv_arg(args.last());
    if call.name == "collaboration" {
        let n = b.title.authors.len();
        b.title.collaborations.push((n, body));
        return true;
    }
    let mut text = Vec::new();
    if call.name != "thanks" {
        // the optional prefix (`\altaffiliation[Also at ]{..}`)
        if let Some(pre) = args
            .iter()
            .find(|x| matches!(x.shape, folio_syntax::ast::ArgShape::Bracket))
        {
            text.extend(b.conv_arg(Some(pre)));
        }
    }
    if call.name == "homepage" || call.name == "email" {
        let u = b.arg_text(args.last()).unwrap_or_default();
        text.push(Node::Url(u.trim().to_string()));
    } else {
        text.extend(body);
    }
    let n = {
        let c = &mut super::api::state::<RevtexNotes>(b).0;
        *c += 1;
        *c
    };
    let note = Node::Footnote {
        mark: crate::build::fnsymbol(n),
        body: text,
        minipage: false,
    };
    match b.title.authors.last_mut() {
        Some(a) => a.push(note),
        None => {
            if let Some(t) = b.title.title.as_mut() {
                t.push(note);
            } else {
                b.title.thanks.push(vec![note]);
            }
        }
    }
    true
}

/// The number of revtex front-matter notes so far.
#[derive(Default)]
struct RevtexNotes(usize);

/// `\institute`, `\address`, `\affiliation`: an affiliation of the last author.
fn affiliation(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let c = call.cmd;
    let name = call.name;
    let arg = c
        .args
        .iter()
        .rev()
        .find(|x| matches!(x.value, ArgValue::Nodes(_)));
    let who = if name == "institute" {
        usize::MAX
    } else {
        b.title.authors.len().saturating_sub(1)
    };
    if name == "institute" && b.class.name == "llncs" {
        // llncs's `\institutename`: `\and` starts the next institute on a line of its
        // own, each marked `$^{n}$\enspace` when there are several
        let ids = match arg.map(|x| &x.value) {
            Some(ArgValue::Nodes(n)) => n.clone(),
            _ => Vec::new(),
        };
        let mut parts: Vec<Vec<folio_syntax::NodeId>> = vec![Vec::new()];
        for id in ids {
            if b.ast.command_name(id) == Some("and") {
                parts.push(Vec::new());
            } else if let Some(p) = parts.last_mut() {
                p.push(id);
            }
        }
        let numbered = parts.len() > 1;
        for (i, ids) in parts.into_iter().enumerate() {
            let mut o = Vec::new();
            b.list(&ids, &mut o);
            while matches!(o.first(), Some(Node::Space | Node::ParBreak)) {
                o.remove(0);
            }
            while matches!(o.last(), Some(Node::Space | Node::ParBreak)) {
                o.pop();
            }
            if numbered {
                o.splice(
                    0..0,
                    [
                        Node::Box {
                            kind: BoxKind::Sup,
                            body: vec![Node::Text((i + 1).to_string())],
                        },
                        Node::HSpace {
                            len: crate::tree::LengthExpr(".5em".into()),
                            star: false,
                        },
                    ],
                );
            }
            b.title.affils.push((who, o));
        }
        return true;
    }
    if name == "affiliation" && is_acm(b) {
        // acmart: the parts are kept for the journal formats' author lines and the
        // authors' addresses note (`address_line` records them)
        super::api::state::<AcmParts>(b).0 = Some(Vec::new());
        let nodes = b.conv_arg(arg);
        let parts = super::api::state::<AcmParts>(b)
            .0
            .take()
            .unwrap_or_default();
        b.title
            .acm
            .addresses
            .push(crate::tree::AcmAddr::Affiliation(parts));
        b.title.affils.push((who, nodes));
        return true;
    }
    let nodes = match b.arg_src(arg).and_then(|s| els_keyval_address(&s)) {
        Some(text) => super::api::words(&text),
        None => b.conv_arg(arg),
    };
    b.title.affils.push((who, nodes));
    true
}

/// The parts of the acmart `\affiliation` being converted (`address_line` adds them).
#[derive(Default)]
struct AcmParts(Option<Vec<(String, Vec<Node>)>>);

/// elsarticle's key-value `\affiliation{organization={..}, city={..}, ..}`: the values
/// joined by `, ` (as elsarticle's `\@affiliation` prints them); `None` for plain text.
fn els_keyval_address(src: &str) -> Option<String> {
    const KEYS: &[&str] = &[
        "organization",
        "addressline",
        "city",
        "postcode",
        "state",
        "country",
    ];
    let t = src.trim();
    if !KEYS.iter().any(|k| t.starts_with(k)) {
        return None;
    }
    let mut vals = Vec::new();
    let mut depth = 0i32;
    let mut cur = String::new();
    for ch in t.chars().chain(std::iter::once(',')) {
        match ch {
            // the braces around a value are not part of it
            '{' => {
                depth += 1;
                if depth == 1 {
                    continue;
                }
            }
            '}' => {
                depth -= 1;
                if depth == 0 {
                    continue;
                }
            }
            ',' if depth == 0 => {
                if let Some((_, v)) = cur.split_once('=') {
                    vals.push(v.trim().to_string());
                }
                cur.clear();
                continue;
            }
            _ => {}
        }
        cur.push(ch);
    }
    Some(vals.join(", "))
}

/// acmart's address parts: one line each.
fn address_line(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let c = call.cmd;
    if is_acm(b) {
        let text = b.conv_arg(c.args.last());
        if let Some(parts) = super::api::state::<AcmParts>(b).0.as_mut() {
            parts.push((call.name.to_string(), text.clone()));
        }
        // acmart's conference formats: institution and department on lines of their own,
        // city, state and country run on, joined by `, ` (`\@ACM@addtoaddress`); the
        // street address and postcode are not printed
        match call.name {
            "streetaddress" | "postcode" => {}
            "city" | "state" | "country" => {
                while matches!(out.last(), Some(Node::Space)) {
                    out.pop();
                }
                if !matches!(out.last(), None | Some(Node::LineBreak { .. })) {
                    out.push(Node::Text(",".into()));
                    out.push(Node::Space);
                }
                out.extend(text);
            }
            _ => {
                out.extend(text);
                out.push(Node::LineBreak {
                    space: None,
                    star: false,
                });
            }
        }
        return true;
    }
    out.extend(b.conv_arg(c.args.last()));
    out.push(Node::LineBreak {
        space: None,
        star: false,
    });
    true
}

/// `IEEEtran`'s abstract-and-index-terms text and author marks (SPEC §5.7):
/// `\IEEEtitleabstractindextext{..}` is set by `\maketitle` under the authors in the
/// transmag and compsoc journal formats, else where `\IEEEdisplaynontitleabstractindextext`
/// stands; `\IEEEauthorrefmark{n}` is a superscript mark, the number in transmag, else
/// the n-th footnote symbol.
fn ieee_title_text(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    if b.settings.class_style.module != Some("IEEEtran") {
        return false;
    }
    let has = |b: &Builder<'_>, o: &str| b.class.options.iter().any(|x| x == o);
    let in_title = has(b, "transmag") || (has(b, "compsoc") && !has(b, "conference"));
    match call.name {
        "IEEEauthorrefmark" => {
            let n = b.arg_text(call.cmd.args.last()).unwrap_or_default();
            let n = n.trim().to_string();
            let mark = if has(b, "transmag") {
                n
            } else {
                n.parse::<usize>().map_or(n.clone(), crate::build::fnsymbol)
            };
            out.push(Node::FootnoteMark(mark));
        }
        "IEEEtitleabstractindextext" => {
            let body = b.conv_arg(call.cmd.args.last());
            if in_title {
                b.title.under_authors = Some(body);
            } else {
                super::api::state::<IeeeAbstractText>(b).0 = Some(body);
            }
        }
        _ => {
            if let Some(body) = super::api::state::<IeeeAbstractText>(b).0.take() {
                out.extend(body);
            }
        }
    }
    true
}

/// `IEEEtran`'s `\appendices` (SPEC §5.7): each later `\section{title}` is an
/// unnumbered head `Appendix A` with the title on a line of its own (`Appendix B` alone
/// for an empty title); `\ref` gives the letter.
fn ieee_appendices(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    if b.settings.class_style.module != Some("IEEEtran") {
        return false;
    }
    if call.name == "appendices" {
        super::api::state::<IeeeAppendices>(b).0 = true;
        return false; // the kernel resets and letters the section counter
    }
    let args = &call.cmd.args;
    let star = matches!(args.first().map(|x| &x.value), Some(ArgValue::Bool(true)));
    if star || !super::api::state::<IeeeAppendices>(b).0 {
        return false;
    }
    let title = b.conv_arg(args.get(2));
    let plain = crate::tree::plain_text(&title);
    let _ = b.refstep("section", plain);
    let letter = b.counters.the("section");
    let mut head = vec![Node::Text("Appendix".into()), Node::Tie, Node::Text(letter)];
    // the contents entry: `Appendix A: title`
    let mut entry = head.clone();
    if title.iter().any(|n| !matches!(n, Node::Space)) {
        entry.push(Node::Text(":".into()));
        entry.push(Node::Space);
        entry.extend(title.iter().cloned());
        head.push(Node::LineBreak {
            space: None,
            star: true,
        });
        head.extend(title);
    }
    b.heading_of("section", true, true, Some(entry), head, out);
    true
}

/// `\appendices` was given (`IEEEtran`).
#[derive(Default)]
struct IeeeAppendices(bool);

/// `\IEEEtitleabstractindextext`'s text, kept for `\IEEEdisplaynontitleabstractindextext`.
#[derive(Default)]
struct IeeeAbstractText(Option<Vec<Node>>);

/// `IEEEtran`'s `\IEEEPARstart{T}{his}`: the first word in capitals (the two-line drop
/// cap is not modelled, D-063).
fn ieee_parstart(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let a = &call.cmd.args;
    out.extend(b.conv_arg(a.first()));
    let rest = b.conv_arg(a.get(1));
    out.extend(rest.into_iter().map(|n| match n {
        Node::Text(s) => Node::Text(s.to_uppercase()),
        other => other,
    }));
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
        // llncs: `\unskip$^{#1}$`
        while matches!(out.last(), Some(Node::Space)) {
            out.pop();
        }
        let t = b.conv_arg(a(0));
        out.push(Node::Box {
            kind: BoxKind::Sup,
            body: t,
        });
    }
    if name == "IEEEmembership" {
        // `, Member, IEEE` after the name: italic
        let t = b.conv_arg(a(0));
        out.push(Node::Group(
            std::iter::once(Node::Font(FontDecl::Shape(Shape::Italic)))
                .chain(t)
                .collect(),
        ));
    }
    if name == "journal" {
        // elsarticle's footer: Preprint submitted to <journal>
        let j = b.arg_text(a(0)).unwrap_or_default();
        b.settings
            .names
            .insert("@journal".into(), j.trim().to_string());
    }
    if name == "acmConference" && args.len() >= 5 {
        b.title.acm_conference = (1..5).map(|i| b.conv_arg(a(i))).collect();
    }
    if name == "copyrightyear" {
        b.title.copyright_year = b.arg_text(a(0));
    }
    if name == "acmYear" {
        b.title.acm_year = b.arg_text(a(0));
    }
    if name == "email" && is_acm(b) && !b.title.authors.is_empty() {
        // acmart's conference formats: the address on a line of its own below the
        // affiliation (`\nolinkurl`, in the class's `\urlstyle{rm}`)
        let e = b.arg_text(args.last()).unwrap_or_default();
        let who = b.title.authors.len() - 1;
        b.title
            .affils
            .push((who, vec![Node::Url(e.trim().to_string())]));
    }
    if name == "acmSubmissionID" {
        let id = b.arg_text(a(0)).unwrap_or_default();
        b.settings.names.insert("@acmSubmissionID".into(), id);
    }
    if is_acm(b) {
        acm_metadata(b, call);
    }
    true
}

/// acmart's metadata the journal formats print (SPEC §5.7): the `\addresses` entries of
/// `\email` and the author notes, `\ccsdesc`, `\setcopyright`, the journal and conference
/// data, `\authorsaddresses` and `\settopmatter`.
fn acm_metadata(b: &mut Builder<'_>, call: &Call<'_>) {
    use crate::tree::AcmAddr;
    let args = &call.cmd.args;
    let last = args.last();
    let text = |b: &Builder<'_>| b.arg_text(last).map(|s| s.trim().to_string());
    let opt = args
        .iter()
        .find(|x| matches!(x.shape, folio_syntax::ast::ArgShape::Bracket));
    match call.name {
        "email" => {
            let e = text(b).unwrap_or_default();
            b.title.acm.addresses.push(AcmAddr::Email(e));
        }
        "authornote" => {
            let note = b.conv_arg(last);
            b.title.acm.author_notes.push(note);
            b.title.acm.addresses.push(AcmAddr::NoteMark(None));
        }
        "authornotemark" => {
            let n = opt.and_then(|o| b.arg_text(Some(o))?.trim().parse().ok());
            b.title.acm.addresses.push(AcmAddr::NoteMark(n));
        }
        "ccsdesc" => {
            let weight = opt
                .and_then(|o| b.arg_text(Some(o))?.trim().parse().ok())
                .unwrap_or(100);
            let body = b.conv_arg(last);
            // `General~Specific`
            let cut = body.iter().position(|n| matches!(n, Node::Tie));
            let (general, specific) = match cut {
                Some(i) => (body[..i].to_vec(), body[i + 1..].to_vec()),
                None => (body, Vec::new()),
            };
            b.title.acm.concepts.push((weight, general, specific));
        }
        "setcopyright" => b.title.acm.copyright = text(b),
        "acmJournal" => b.title.acm.journal = text(b),
        "acmVolume" => b.title.acm.volume = text(b),
        "acmNumber" => b.title.acm.number = text(b),
        "acmArticle" => b.title.acm.article = text(b),
        "acmMonth" => b.title.acm.month = text(b),
        "acmDOI" => b.title.acm.doi = text(b),
        "acmISBN" => b.title.acm.isbn = text(b),
        "acmBooktitle" => b.title.acm.booktitle = Some(b.conv_arg(last)),
        "authorsaddresses" => b.title.acm.authors_addresses = Some(b.conv_arg(last)),
        "acmConference" => {
            // `\acmConference[short]{name}{date}{venue}`: the short name defaults to the
            // name
            let m: Vec<_> = args
                .iter()
                .filter(|x| !matches!(x.shape, folio_syntax::ast::ArgShape::Bracket))
                .collect();
            if m.len() == 3 {
                let name = b.conv_arg(Some(m[0]));
                let short = match opt {
                    Some(o) => b.conv_arg(Some(o)),
                    None => name.clone(),
                };
                let date = b.conv_arg(Some(m[1]));
                let venue = b.conv_arg(Some(m[2]));
                b.title.acm.conference = Some([short, name, date, venue]);
            }
        }
        "settopmatter" => {
            let src = text(b).unwrap_or_default();
            for kv in src.split(',') {
                let (k, v) = kv.split_once('=').unwrap_or((kv, "true"));
                let v = v.trim() == "true";
                match k.trim() {
                    "printacmref" => b.title.acm.print_acmref = Some(v),
                    "printccs" => b.title.acm.print_ccs = Some(v),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

/// acmart or its aamas fork (the conference formats' title block).
fn is_acm(b: &Builder<'_>) -> bool {
    matches!(b.settings.class_style.module, Some("acmart" | "aamas"))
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
    if is_acm(b) {
        b.title
            .acm
            .addresses
            .push(crate::tree::AcmAddr::Author(nodes.clone()));
    }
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
        // IEEEtran: \small\bfseries\textit{Index Terms}---; transmag's after
        // \vspace{1\baselineskip} and indented by its \parindent (1em)
        if b.class.options.iter().any(|o| o == "transmag") {
            // the environment is \small throughout: its \baselineskip (10pt) is the
            // paragraph's and the \vspace's
            out.push(Node::ParBreak);
            out.push(Node::Font(FontDecl::Size(Size::Small)));
            out.push(Node::VSkip {
                len: crate::tree::LengthExpr("10pt".into()),
                add: false,
            });
            out.push(Node::NoIndent);
            out.push(Node::Kern(crate::tree::LengthExpr("10pt".into())));
        }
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

/// acmart's `teaserfigure`: a figure (numbered, with its caption) that `\maketitle`
/// sets under the author block, across the page (SPEC §5.7).
fn teaser(b: &mut Builder<'_>, call: &EnvCall<'_>, _out: &mut Vec<Node>) -> bool {
    if b.settings.class_style.title != crate::classes::TitleKind::Acm {
        return false;
    }
    let body = b.float_body(crate::tree::FloatKind::Figure, call.env);
    b.title.under_authors = Some(body);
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
    // the graphical abstract and highlights pages come first
    for page in std::mem::take(&mut super::api::state::<ElsPages>(b).0) {
        out.extend(page);
    }
    out.extend(body);
    out.push(Node::TitleBlock(Box::new(b.title.clone())));
    true
}

/// elsarticle's `graphicalabstract` and `highlights` pages, set before the title page.
#[derive(Default)]
struct ElsPages(Vec<Vec<Node>>);

/// elsarticle's `graphicalabstract`/`highlights`: a page of its own headed *Graphical
/// Abstract* or *Highlights* (`\Large`) and the title; the highlights are an `itemize`.
fn els_page(b: &mut Builder<'_>, call: &EnvCall<'_>, _out: &mut Vec<Node>) -> bool {
    if b.settings.class_style.title != crate::classes::TitleKind::Els {
        return false;
    }
    let ids = &call.env.body;
    let highlights = call.name == "highlights";
    let mut page = vec![
        Node::ParBreak,
        Node::NoIndent,
        Node::Group(vec![
            Node::Font(FontDecl::Size(Size::Large1)),
            Node::Text(
                if highlights {
                    "Highlights"
                } else {
                    "Graphical Abstract"
                }
                .into(),
            ),
        ]),
        Node::ParBreak,
    ];
    if let Some(t) = b.title.title.clone() {
        page.push(Node::NoIndent);
        page.extend(t);
        page.push(Node::ParBreak);
    }
    if highlights {
        // \item-separated lines as an itemize
        let ast = b.ast;
        let mut segs: Vec<Vec<folio_syntax::NodeId>> = Vec::new();
        for &id in ids {
            if ast.command_name(id) == Some("item") {
                segs.push(Vec::new());
            } else if let Some(s) = segs.last_mut() {
                s.push(id);
            }
        }
        let items = segs
            .into_iter()
            .map(|s| {
                let mut body = Vec::new();
                b.list(&s, &mut body);
                crate::tree::Item {
                    label: vec![Node::Text("\u{2022}".into())],
                    explicit: true,
                    body,
                    indent: None,
                }
            })
            .collect();
        let total = b.list_depth[3].saturating_add(1);
        page.push(Node::List {
            kind: crate::tree::ListKind::Itemize,
            depth: (1, total),
            items,
            opts: Box::default(),
        });
    } else {
        b.list(ids, &mut page);
    }
    page.push(Node::ClearPage { double: false });
    super::api::state::<ElsPages>(b).0.push(page);
    true
}

#[cfg(test)]
mod tests {
    use crate::testing::compile;

    /// SPEC §5.7: llncs's `\inst{n}` is a superscript, and `\institute{A \and B}` sets
    /// each institute on a line of its own, numbered when there are several.
    #[test]
    fn s5_7_llncs_institutes_are_numbered_lines() {
        let c = compile(
            "\\documentclass{llncs}\\begin{document}\\title{T}\
             \\author{A B\\inst{1} \\and C D\\inst{2}}\
             \\institute{Univ One \\and Univ Two}\\maketitle x\\end{document}",
        );
        let Some(t) = c.text() else { return };
        let lines: Vec<&str> = t.lines().collect();
        assert!(lines.iter().any(|l| l.ends_with("Univ One")), "{t}");
        assert!(lines.iter().any(|l| l.ends_with("Univ Two")), "{t}");
        assert!(!lines.iter().any(|l| l.contains("One Univ Two")), "{t}");
    }
}
