//! hyperref and url (SPEC §7.1): links, anchors and `\hypersetup` (the PDF info and link
//! colours).

use super::{Call, Load, Module};
use crate::build::Builder;
use crate::keyval;
use crate::tree::Node;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["hyperref", "url"],
    load: Some(load),
    commands: &[
        (&["url", "nolinkurl", "path"], url),
        (&["doi"], doi),
        (&["href"], href),
        (&["hyperlink"], hyperlink),
        (&["hypertarget"], hypertarget),
        (&["texorpdfstring"], texorpdfstring),
        (&["hypersetup"], hypersetup),
    ],
    ..Module::EMPTY
};

fn url(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    let name = call.name;
    let u = b.arg_text(a(0)).unwrap_or_default();
    if name == "url" {
        out.push(Node::Link {
            target: u.clone(),
            body: vec![Node::Url(u)],
        });
    } else {
        out.push(Node::Url(u));
    }
    true
}

fn doi(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    // natbib's .bbl `\doi` (`doi: \begingroup\urlstyle{rm}\Url`): the
    // identifier verbatim; doi.sty links it to https://doi.org/ (SPEC §7.1)
    let u = b.arg_text(a(0)).unwrap_or_default();
    out.push(Node::Text("doi:".into()));
    out.push(Node::Space);
    // with url.sty (or hyperref, which loads it) the `.bbl`'s `\doi` is
    // `\begingroup\urlstyle{rm}\Url`: breakable like `\url`; else `doi: #1`
    let text = if b.settings.packages.contains_key("url")
        || b.settings.packages.contains_key("hyperref")
    {
        Node::UrlRm(u.clone())
    } else {
        Node::Group(vec![Node::Text(u.clone())])
    };
    if b.settings.packages.contains_key("doi") {
        out.push(Node::Link {
            target: format!("https://doi.org/{u}"),
            body: vec![text],
        });
    } else {
        out.push(text);
    }
    true
}

fn href(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    // `\href[opts]{url}{text}`; two arguments when a package's fallback
    // `\def\href#1#2{{#2}}` in a branch not taken (acl.sty without hyperref) gave the
    // parser its signature
    let (ui, bi) = if args.len() == 2 { (0, 1) } else { (1, 2) };
    let u = b.arg_text(a(ui)).unwrap_or_default();
    let body = b.conv_arg(a(bi));
    out.push(Node::Link { target: u, body });
    true
}

fn hyperlink(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    let t = b.arg_text(a(0)).unwrap_or_default();
    let body = b.conv_arg(a(1));
    out.push(Node::Link {
        target: format!("#{t}"),
        body,
    });
    true
}

fn hypertarget(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    let t = b.arg_text(a(0)).unwrap_or_default();
    out.push(Node::Anchor(t));
    let body = b.conv_arg(a(1));
    out.push(Node::Group(body));
    true
}

fn texorpdfstring(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    let body = b.conv_arg(a(0));
    out.extend(body);
    true
}

fn hypersetup(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    let s = b.arg_src(a(0)).unwrap_or_default();
    for (k, v) in keyval::pairs(&s) {
        b.settings.pdf_info.insert(k, v);
    }
    true
}

/// `\usepackage[options]{hyperref}`: links on; the options are `\hypersetup` keys.
fn load(b: &mut Builder<'_>, l: &Load<'_>) {
    if l.name != "hyperref" {
        return;
    }
    b.settings.hyperref = true;
    for o in l.options {
        let (k, v) = o.split_once('=').unwrap_or((o, ""));
        b.settings
            .pdf_info
            .insert(k.to_string(), keyval::strip_braces(v).to_string());
    }
}
