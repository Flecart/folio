//! ICML's style (`icml2026.sty`, SPEC §5.7): a package that sets the page like a class.
//! Its class data is `classes.rs`'s `icml`; the commands here build the title block,
//! the author list and the affiliations notice.

use super::{Call, EnvCall, Load, Module};
use crate::build::Builder;
use crate::tree::{BoxKind, FontDecl, LengthExpr, Node, PageVar, ParDecl, Series, Size};

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["icml2026"],
    load: Some(load),
    commands: &[
        (&["icmltitle"], icmltitle),
        (&["icmltitlerunning"], icmltitlerunning),
        (&["icmlsetsymbol"], icmlsetsymbol),
        (&["icmlauthor"], icmlauthor),
        (&["icmlaffiliation"], icmlaffiliation),
        (&["icmlcorrespondingauthor"], icmlcorrespondingauthor),
        (&["icmlEqualContribution"], icml_equal_contribution),
        (&["printAffiliationsAndNotice"], print_affiliations),
        (&["icmlkeywords"], super::ignore),
    ],
    environments: &[(&["icmlauthorlist"], icmlauthorlist)],
    ..Module::EMPTY
};

fn icmltitle(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    let t = b.conv_arg(a(0));
    if !b.settings.fancy.head.iter().any(|(k, _)| k == "C") {
        running_title(b, t.clone());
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
    // keep: {\center\baselineskip 18pt ..}: the center's \topsep + \partopsep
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
    true
}

fn icmltitlerunning(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    let t = b.conv_arg(a(0));
    running_title(b, t);
    true
}

fn icmlsetsymbol(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    let k = b.arg_text(a(0)).unwrap_or_default();
    let v = b.arg_text(a(1)).unwrap_or_default();
    b.pkg.icml.symbols.push((k, v));
    true
}

fn icmlauthor(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    let show = b.settings.names.contains_key("@icmlshow");
    let keys: Vec<String> = b
        .arg_text(a(1))
        .unwrap_or_default()
        .split(',')
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty())
        .collect();
    let (name, keys) = if show {
        (b.conv_arg(a(0)), keys)
    } else if b.pkg.icml.anon_done {
        return true;
    } else {
        b.pkg.icml.anon_done = true;
        (
            crate::build::words_nodes("Anonymous Authors"),
            vec!["@anon".to_string()],
        )
    };
    let mut g = vec![Node::Font(FontDecl::Series(Series::Bold))];
    g.extend(name);
    out.push(Node::Group(g));
    out.push(Node::Kern(LengthExpr("0.16667em".into())));
    for k in keys {
        let mark = if let Some((_, sym)) = b.pkg.icml.symbols.iter().find(|(s, _)| *s == k) {
            sym.clone()
        } else {
            if !b.pkg.icml.order.contains(&k) {
                b.pkg.icml.order.push(k.clone());
            }
            let n = b.pkg.icml.order.iter().position(|x| *x == k).unwrap_or(0);
            (n + 1).to_string()
        };
        out.push(Node::Box {
            kind: BoxKind::Sup,
            body: vec![Node::Text(mark), Node::Kern(LengthExpr("0.16667em".into()))],
        });
    }
    out.push(Node::Space);
    true
}

fn icmlaffiliation(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    let k = b.arg_text(a(0)).unwrap_or_default();
    let v = b.conv_arg(a(1));
    b.pkg.icml.names.push((k, v));
    true
}

fn icmlcorrespondingauthor(b: &mut Builder<'_>, call: &Call<'_>, _out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    let mut n = b.conv_arg(a(0));
    n.push(Node::Space);
    n.push(Node::Text(format!(
        "\u{F03C}{}\u{F03E}",
        b.arg_text(a(1)).unwrap_or_default()
    )));
    b.pkg.icml.corresp.push(n);
    true
}

fn icml_equal_contribution(_b: &mut Builder<'_>, _call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    out.push(Node::Box {
        kind: BoxKind::Sup,
        body: vec![Node::Text("*".into())],
    });
    out.extend(crate::build::words_nodes("Equal contribution "));
    true
}

fn print_affiliations(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    let show = b.settings.names.contains_key("@icmlshow");
    let mut body = Vec::new();
    if show {
        body.extend(b.conv_arg(a(0)));
    }
    if show {
        for (i, k) in b.pkg.icml.order.clone().iter().enumerate() {
            body.push(Node::Box {
                kind: BoxKind::Sup,
                body: vec![Node::Text((i + 1).to_string())],
            });
            match b.pkg.icml.names.iter().find(|(n, _)| n == k) {
                Some((_, t)) => body.extend(t.clone()),
                None => {
                    body.extend(crate::build::words_nodes(
                        "AUTHORERR: Missing \\icmlaffiliation.",
                    ));
                }
            }
            body.push(Node::Space);
        }
    } else {
        body.push(Node::Box {
            kind: BoxKind::Sup,
            body: vec![Node::Text("1".into())],
        });
        body.extend(crate::build::words_nodes(
            "Anonymous Institution, Anonymous City, Anonymous Region, Anonymous Country",
        ));
    }
    while matches!(body.last(), Some(Node::Space)) {
        body.pop();
    }
    body.push(Node::Text(".".into()));
    body.push(Node::Space);
    body.extend(crate::build::words_nodes("Correspondence to:"));
    body.push(Node::Space);
    if show {
        for (i, c) in b.pkg.icml.corresp.clone().into_iter().enumerate() {
            if i > 0 {
                body.push(Node::Text(",".into()));
                body.push(Node::Space);
            }
            body.extend(c);
        }
    } else {
        body.extend(crate::build::words_nodes(
            "Anonymous Author \u{F03C}anon.email@domain.com\u{F03E}",
        ));
    }
    body.push(Node::Text(".".into()));
    body.push(Node::LineBreak {
        space: None,
        star: false,
    });
    let notice = b
        .settings
        .names
        .get("@icmlnotice")
        .cloned()
        .unwrap_or_default();
    body.extend(crate::build::words_nodes(&notice));
    out.push(Node::Footnote {
        mark: String::new(),
        body,
        minipage: false,
    });
    true
}

fn icmlauthorlist(b: &mut Builder<'_>, call: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    let e = call.env;
    // keep: \setlength\topsep{0pt}\setlength\parskip{0pt}\begin{center}
    let mut body = vec![
        Node::Par(ParDecl::Centering),
        Node::SetLength {
            name: "parskip".into(),
            value: LengthExpr("0pt".into()),
            add: false,
        },
    ];
    b.list(&e.body, &mut body);
    body.push(Node::ParBreak);
    out.push(Node::ParBreak);
    // keep: the `center` trivlist starts and ends in vertical mode: `\addvspace` of `\topsep`
    // (0pt) + the style's `\partopsep` (1pt plus .5pt minus .5pt) on both sides
    let partopsep = || Node::VSkip {
        len: LengthExpr("1pt plus 0.5pt minus 0.5pt".into()),
        add: true,
    };
    out.push(partopsep());
    out.push(Node::Group(body));
    out.push(partopsep());
    true
}

/// ICML's running title: `\fancyhead[C]{\small\bf title}`.
fn running_title(b: &mut Builder<'_>, t: Vec<Node>) {
    b.settings.fancy.head.retain(|(k, _)| k != "C");
    let mut g = vec![
        Node::Font(FontDecl::Size(Size::Small)),
        Node::Font(FontDecl::Series(Series::Bold)),
    ];
    g.extend(t);
    b.settings
        .fancy
        .head
        .push(("C".into(), vec![Node::Group(g)]));
    if !b.settings.fancy.foot.iter().any(|(k, _)| k == "C") {
        b.settings
            .fancy
            .foot
            .push(("C".into(), vec![Node::PageVar(PageVar::Page)]));
    }
}

/// `\usepackage[options]{icml2026}`: the class-like module (SPEC §5.7), the ruler of
/// a submission, the notice and the style's `\hypersetup`.
fn load(b: &mut Builder<'_>, l: &Load<'_>) {
    let (name, opts, span) = (l.name, l.options, l.span);
    if !l.first {
        return;
    }
    let Some(m) = crate::classes::lookup_package(name, opts) else {
        return;
    };
    b.settings.packages.insert(name.to_string(), opts.to_vec());
    b.apply_class_module(m, span);
    let show = opts.iter().any(|o| o == "accepted" || o == "preprint");
    if !show {
        b.settings.ruler = Some(crate::classes::Ruler::Icml);
    }
    let notice = if opts.iter().any(|o| o == "accepted") {
        "Proceedings of the 43rd International Conference on Machine Learning, \
         Seoul, South Korea. PMLR 306, 2026. Copyright 2026 by the author(s)."
            .to_string()
    } else if opts.iter().any(|o| o == "preprint") {
        format!(
            "Preprint. {}.",
            crate::build::today(&b.language, b.settings.today)
        )
    } else {
        "Preliminary work. Under review by the International Conference on \
         Machine Learning (ICML). Do not distribute."
            .to_string()
    };
    b.settings.names.insert("@icmlnotice".into(), notice);
    // keep: its \hypersetup: colorlinks in mydarkblue, no borders
    b.settings
        .colors
        .define_model("mydarkblue", "rgb", "0,0.08,0.45");
    for (k, v) in [
        ("colorlinks", "true"),
        ("linkcolor", "mydarkblue"),
        ("citecolor", "mydarkblue"),
        ("urlcolor", "mydarkblue"),
        ("filecolor", "mydarkblue"),
    ] {
        b.settings.pdf_info.insert(k.into(), v.into());
    }
    if show {
        b.settings.names.insert("@icmlshow".into(), "1".into());
    }
}
