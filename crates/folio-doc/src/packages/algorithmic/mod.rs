//! Pseudocode (SPEC §5.8): owns `algorithm` (algorithm.sty's ruled float), `algorithmic`
//! (algorithmic.sty), `algorithmicx`/`algpseudocode`/`algcompatible` and algorithm2e
//! (its line walker is `algorithm2e.rs`, its TeX `algorithm2e.tex`). Entry points:
//! `MODULE` (the `algorithmic` and `algorithm` environment handlers, `\floatname`), the
//! TeX layers `algorithmic.tex`, `algorithmicx.tex`, `algpseudocode.tex`,
//! `algcompatible.tex`; signatures in `folio-syntax/signatures/algorithmic{,x}.sig`.
//!
//! The packages' commands and keywords are folio's own TeX (`*.tex` here, spliced after
//! the `\usepackage` like a package file, [`Module::preludes`]), so a document's
//! `\renewcommand{\algorithmicrequire}{..}` or `\algrenewcommand` works as in LaTeX.
//! They lower to five primitives whose layout is native: `\FolioAlgLine` (a numbered
//! line), `\FolioAlgOpen`/`\FolioAlgClose` (a block), `\FolioAlgItem{label}` (an
//! unnumbered line with a label: `\Require`, `\Statex`) and `\FolioAlgEnd{text}` (an
//! end line, dropped by the `noend` option). The `algorithmic` environment is the
//! packages' list: labels `\footnotesize 1:` in a `1.2em` box, `\labelsep 0.5em`,
//! `\topsep 0.2em`, no item or paragraph skips; blocks indent the first line by
//! `\algorithmicindent` (algorithmicx, 1.5em) or the whole item (algorithmic.sty's
//! nested lists, 1em).

mod algorithm2e;

use super::{Call, EnvCall, Load, Module};
use crate::build::Builder;
use crate::tree::{FloatKind, FontDecl, Item, LengthExpr, ListKind, ListOpts, Node, Series, Size};
use folio_syntax::ast::NodeKind;
use folio_syntax::NodeId;
use std::collections::HashMap;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &[
        "algorithm",
        "algorithmic",
        "algorithmicx",
        "algpseudocode",
        "algcompatible",
        "algorithm2e",
    ],
    load: Some(load),
    commands: &[
        (&["FolioAlgLine", "FolioAlgItem", "FolioAlgEnd"], stray_line),
        (
            &[
                "FolioAlgOpen",
                "FolioAlgClose",
                "algstore",
                "algrestore",
                "algsetup",
                "alglanguage",
                "algnewlanguage",
                "algrenewtext",
                "algnotext",
                "algtext",
                "listofalgorithms",
            ],
            super::ignore,
        ),
        (&["floatname"], floatname),
        (
            &[
                "DontPrintSemicolon",
                "PrintSemicolon",
                "LinesNumbered",
                "LinesNumberedHidden",
                "LinesNotNumbered",
                "SetAlgoNoEnd",
                "SetAlgoVlined",
                "SetAlgoLined",
                "SetAlgoNoLine",
            ],
            a2e_setting,
        ),
        (&["tcp", "tcc"], a2e_comment),
        (
            &[
                "FolioAlgStop",
                "FolioAlgBlank",
                "SetKwSty",
                "SetFuncSty",
                "SetArgSty",
                "SetDataSty",
                "SetCommentSty",
                "SetProgSty",
                "SetNlSty",
                "SetAlgoNlRelativeSize",
                "SetAlCapFnt",
                "SetAlCapNameFnt",
                "SetAlCapSty",
                "SetAlCapNameSty",
                "SetAlFnt",
                "SetAlTitleFnt",
                "SetAlgoCaptionSeparator",
                "SetAlgoSkip",
                "SetAlgoInsideSkip",
                "SetInd",
                "SetNlSkip",
                "IncMargin",
                "DecMargin",
                "SetVline",
                "SetVlineSkip",
                "RestyleAlgo",
                "SetAlgorithmName",
                "SetAlgoRefName",
                "SetEndCharOfAlgoLine",
                "SetKwInOut",
                "SetKwInput",
                "SetKw",
                "SetKwData",
                "SetKwFunction",
                "SetKwProg",
                "SetKwBlock",
                "SetKwIF",
                "SetKwFor",
                "SetKwRepeat",
                "SetKwSwitch",
                "SetAlgoShortEnd",
                "SetAlgoLongEnd",
                "ResetInOut",
                "SetAlgoHangIndent",
                "SetAlgoNoHangIndent",
                "nl",
                "Indp",
                "Indm",
                "listofalgorithmes",
            ],
            a2e_ignore,
        ),
    ],
    environments: &[
        (&["algorithmic"], algorithmic),
        (&["algorithm", "algorithm*"], algorithm),
    ],
    preludes: &[
        ("algorithmic", include_str!("algorithmic.tex")),
        ("algorithmicx", include_str!("algorithmicx.tex")),
        ("algpseudocode", include_str!("algpseudocode.tex")),
        ("algcompatible", include_str!("algcompatible.tex")),
        ("algorithm2e", include_str!("algorithm2e.tex")),
    ],
    ..Module::EMPTY
};

/// The packages' state.
#[derive(Debug, Default)]
pub(crate) struct AlgState {
    /// `\algstore{name}`: the last line number of a stored algorithmic.
    stored: HashMap<String, u32>,
    /// algorithm.sty's float style (`plain`, `ruled`, `boxed`): `ruled` by default.
    style: Option<String>,
    /// algorithm2e's settings.
    a2e: algorithm2e::Alg2eState,
}

fn load(b: &mut Builder<'_>, l: &Load<'_>) {
    if l.name == "algorithm2e" {
        if !b.counters.exists("algorithm") {
            b.counters.new_counter("algorithm", None);
        }
        // algorithm2e's default style is `plain`; `ruled`/`algoruled` set the
        // caption between rules (`boxed` and the others: an ordinary captioned float)
        let ruled = l.options.iter().any(|o| o == "ruled" || o == "algoruled");
        b.pkg.alg.style = Some(if ruled { "ruled2e" } else { "plain" }.to_string());
        return;
    }
    if l.name != "algorithm" {
        return;
    }
    let within = ["chapter", "section", "subsection"]
        .into_iter()
        .find(|w| l.options.iter().any(|o| o == w));
    if !b.counters.exists("algorithm") {
        b.counters.new_counter("algorithm", within);
    }
    if let Some(s) = ["plain", "ruled", "boxed"]
        .into_iter()
        .find(|s| l.options.iter().any(|o| o == s))
    {
        b.pkg.alg.style = Some(s.to_string());
    }
}

/// algorithm2e's switches (`\DontPrintSemicolon`, `\LinesNumbered`, `\SetAlgoVlined`..).
fn a2e_setting(b: &mut Builder<'_>, call: &Call<'_>, _: &mut Vec<Node>) -> bool {
    b.settings.packages.contains_key("algorithm2e") && algorithm2e::setting(b, call.name)
}

/// algorithm2e's settings that folio accepts without effect.
fn a2e_ignore(b: &mut Builder<'_>, _: &Call<'_>, _: &mut Vec<Node>) -> bool {
    b.settings.packages.contains_key("algorithm2e")
}

/// algorithm2e's `\tcp`/`\tcc` (a starred one in a line is set by the line walker).
fn a2e_comment(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    if !b.settings.packages.contains_key("algorithm2e") {
        return false;
    }
    let a = &call.cmd.args;
    out.extend(algorithm2e::comment(b, call.name, a.get(2)));
    true
}

/// float.sty's `\floatname{algorithm}{name}`.
fn floatname(b: &mut Builder<'_>, call: &Call<'_>, _: &mut Vec<Node>) -> bool {
    let a = &call.cmd.args;
    if b.arg_text(a.first()).as_deref().map(str::trim) != Some("algorithm") {
        return false;
    }
    if let Some(n) = b.arg_src(a.get(1)) {
        b.settings
            .names
            .insert("ALG@name".into(), n.trim().to_string());
    }
    true
}

/// A line primitive outside `algorithmic` (a user environment that uses `\State`):
/// a new unindented line.
fn stray_line(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    out.push(Node::ParBreak);
    out.push(Node::NoIndent);
    if call.name != "FolioAlgLine" {
        out.extend(b.conv_arg(call.cmd.args.first()));
        out.push(Node::Space);
    }
    true
}

/// What starts a line of an algorithmic.
pub(super) enum Start {
    /// `\FolioAlgLine`: numbered, indented to the block.
    Line,
    /// `\FolioAlgItem{label}`.
    Item(Vec<Node>),
}

/// One line: its block depth, start and material.
pub(super) struct Line {
    pub(super) depth: usize,
    pub(super) start: Start,
    pub(super) number: Option<u32>,
    pub(super) body: Vec<Node>,
}

fn algorithmic(b: &mut Builder<'_>, call: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    let e = call.env;
    let freq: u32 = b
        .arg_text(call.arg(0))
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);
    let has = |b: &Builder<'_>, p: &str| b.settings.packages.contains_key(p);
    // algorithmicx's single list, or algorithmic.sty's nested lists
    let algx = ["algorithmicx", "algpseudocode", "algcompatible"]
        .iter()
        .any(|p| has(b, p));
    let noend = ["algorithmic", "algpseudocode", "algcompatible"]
        .iter()
        .any(|p| {
            b.settings
                .packages
                .get(*p)
                .is_some_and(|o| o.iter().any(|x| x == "noend"))
        });
    let indent = if algx {
        b.settings
            .names
            .get("algorithmicindent")
            .map_or_else(|| "1.5em".to_string(), |s| s.trim().to_string())
    } else {
        "\\algorithmicindent".to_string()
    };
    let (size, delim) = line_number_format(b, algx);
    let saved_label = b.cur.clone();
    let mut number = 0u32;
    let mut pre: Vec<Node> = Vec::new();
    let mut lines: Vec<Line> = Vec::new();
    let mut depth = 0usize;
    let mut run: Vec<NodeId> = Vec::new();
    let flush =
        |b: &mut Builder<'_>, run: &mut Vec<NodeId>, lines: &mut Vec<Line>, pre: &mut Vec<Node>| {
            if run.is_empty() {
                return;
            }
            let target = lines.last_mut().map_or(pre, |l| &mut l.body);
            b.list(run, target);
            run.clear();
        };
    for &id in &e.body {
        let ast = b.ast;
        let NodeKind::Command(c) = ast.kind(id) else {
            run.push(id);
            continue;
        };
        let name = ast.str(c.name);
        match name {
            "FolioAlgLine" | "FolioAlgItem" | "FolioAlgEnd" => {
                flush(b, &mut run, &mut lines, &mut pre);
                if name == "FolioAlgEnd" && noend {
                    continue;
                }
                let start = if name == "FolioAlgItem" {
                    Start::Item(b.conv_arg(c.args.first()))
                } else {
                    Start::Line
                };
                let mut body = Vec::new();
                let mut num = None;
                if matches!(start, Start::Line) {
                    number += 1;
                    num = Some(number);
                    b.set_current_label(number.to_string(), "ALG@line");
                    if name == "FolioAlgEnd" {
                        body.extend(b.conv_arg(c.args.first()));
                    }
                }
                lines.push(Line {
                    depth,
                    start,
                    number: num,
                    body,
                });
            }
            "FolioAlgOpen" => {
                flush(b, &mut run, &mut lines, &mut pre);
                depth += 1;
            }
            "FolioAlgClose" => {
                flush(b, &mut run, &mut lines, &mut pre);
                depth = depth.saturating_sub(1);
            }
            "algstore" | "algrestore" => {
                flush(b, &mut run, &mut lines, &mut pre);
                let key = b.arg_text(c.args.last()).unwrap_or_default();
                if name == "algstore" {
                    b.pkg.alg.stored.insert(key, number);
                } else if let Some(&n) = b.pkg.alg.stored.get(&key) {
                    number = n;
                }
            }
            _ => run.push(id),
        }
    }
    flush(b, &mut run, &mut lines, &mut pre);
    b.cur = saved_label;
    let numbered = freq > 0;
    let style = Emit {
        freq,
        size,
        delim,
        bold: false,
        indent,
        first_line: algx,
        left_margin: if numbered { "1.7em" } else { "1em" },
        label_sep: "0.5em",
    };
    pre.push(emit(b, lines, &style));
    out.push(Node::ParBreak);
    out.push(Node::Group(pre));
    true
}

/// How [`emit`] lays out the lines of a pseudocode list.
pub(super) struct Emit {
    /// Every `freq`-th line is numbered (0: none).
    pub(super) freq: u32,
    /// The line numbers' size.
    pub(super) size: Size,
    /// After the number (`:`).
    pub(super) delim: String,
    /// Bold line numbers (algorithm2e's `\NlSty`).
    pub(super) bold: bool,
    /// One block's indentation.
    pub(super) indent: String,
    /// Only a line's first line is indented (algorithmicx's `\hskip\ALG@tlm`); else
    /// the whole item.
    pub(super) first_line: bool,
    /// The list's left margin.
    pub(super) left_margin: &'static str,
    /// The list's `\labelsep`.
    pub(super) label_sep: &'static str,
}

/// The lines as one list (labels: line numbers or `\FolioAlgItem` labels).
pub(super) fn emit(b: &Builder<'_>, lines: Vec<Line>, st: &Emit) -> Node {
    let items = lines
        .into_iter()
        .map(|l| {
            let mut label = Vec::new();
            let mut body = Vec::new();
            match l.start {
                Start::Item(nodes) => label = nodes,
                Start::Line => {
                    if let Some(n) = l.number.filter(|n| st.freq > 0 && n % st.freq == 0) {
                        let mut g = vec![Node::Font(FontDecl::Size(st.size))];
                        if st.bold {
                            g.push(Node::Font(FontDecl::Series(Series::Bold)));
                        }
                        g.push(Node::Text(format!("{n}{}", st.delim)));
                        label.push(Node::Group(g));
                    }
                    if st.first_line && l.depth > 0 {
                        // algorithmicx: \hskip\ALG@tlm on the line's first line only
                        body.push(Node::HSpace {
                            len: LengthExpr(format!("{}*{}", st.indent, l.depth)),
                            star: true,
                        });
                    }
                }
            }
            body.extend(l.body);
            Item {
                label,
                explicit: true,
                body,
                indent: (!st.first_line && l.depth > 0)
                    .then(|| LengthExpr(format!("{}*{}", st.indent, l.depth))),
            }
        })
        .collect();
    let opts = ListOpts {
        no_item_sep: true,
        no_sep: true,
        left_margin: Some(st.left_margin.into()),
        label_sep: Some(st.label_sep.into()),
        top_sep: Some("0.2em".into()),
        ..ListOpts::default()
    };
    let total = b.list_depth[3].saturating_add(1);
    Node::List {
        kind: ListKind::Itemize,
        depth: (1, total),
        items,
        opts: Box::new(opts),
    }
}

/// The line number's size and delimiter: algorithmicx's `\alglinenumber[1]{\footnotesize
/// #1:}`, algorithmic.sty's `\ALC@linenosize` and `\ALC@linenodelimiter`, read off a
/// redefinition of the same shape.
fn line_number_format(b: &Builder<'_>, algx: bool) -> (Size, String) {
    let names = &b.settings.names;
    let size_in = |s: &str| {
        s.split('\\')
            .find_map(|w| Size::from_command(w.trim_matches(|c: char| !c.is_ascii_alphabetic())))
    };
    if algx {
        if let Some(src) = names.get("alglinenumber") {
            let size = size_in(src).unwrap_or(Size::Normal);
            let delim = src.split_once("#1").map_or("", |(_, d)| d.trim());
            return (size, delim.to_string());
        }
        return (Size::Footnote, ":".into());
    }
    let size = names
        .get("ALC@linenosize")
        .and_then(|s| size_in(s))
        .unwrap_or(Size::Footnote);
    let delim = names
        .get("ALC@linenodelimiter")
        .map_or_else(|| ":".to_string(), |s| s.trim().to_string());
    (size, delim)
}

/// algorithm.sty's float: `ruled` (float.sty `\fs@ruled`) draws a 0.8pt rule, the
/// caption `{\bfseries Algorithm n} text` on top, a 0.4pt rule, the body and a 0.4pt
/// rule, 2pt apart; `plain` is an ordinary captioned float; `boxed` frames it.
fn algorithm(b: &mut Builder<'_>, call: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    let e = call.env;
    if !b.counters.exists("algorithm") {
        b.counters.new_counter("algorithm", None);
    }
    let placement = b.arg_text(e.args.first()).unwrap_or_default();
    let a2e = b.settings.packages.contains_key("algorithm2e");
    let mut body = if a2e {
        b.float_body_with(FloatKind::Algorithm, e, algorithm2e::body)
    } else {
        b.float_body(FloatKind::Algorithm, e)
    };
    let style = b.pkg.alg.style.clone().unwrap_or_else(|| "ruled".into());
    if style == "ruled" || style == "ruled2e" {
        body = ruled(body, style == "ruled2e");
    }
    out.push(Node::Float {
        kind: FloatKind::Algorithm,
        placement,
        body,
        wide: call.name.ends_with('*'),
    });
    true
}

/// `colon`: algorithm2e's `Algorithm 1:` (algorithm.sty: `Algorithm 1`).
fn ruled(body: Vec<Node>, colon: bool) -> Vec<Node> {
    let rule = |h: &str| Node::Rule {
        raise: None,
        width: LengthExpr(String::new()),
        height: LengthExpr(h.into()),
    };
    let kern = || Node::VSkip {
        len: LengthExpr("2pt".into()),
        add: false,
    };
    let mut caption = None;
    let mut rest = Vec::new();
    for n in body {
        match n {
            Node::Caption(c) if caption.is_none() && !c.sub => caption = Some(c),
            other => rest.push(other),
        }
    }
    let mut out = vec![rule("0.8pt"), kern()];
    if let Some(c) = caption {
        out.push(Node::ParBreak);
        out.push(Node::NoIndent);
        if !c.label.is_empty() {
            out.push(Node::Group(vec![
                Node::Font(FontDecl::Series(Series::Bold)),
                Node::Text(if colon {
                    format!("{}:", c.label)
                } else {
                    c.label
                }),
            ]));
            out.push(Node::Space);
        }
        out.extend(c.text);
        out.push(Node::ParBreak);
        out.extend([kern(), rule("0.4pt"), kern()]);
    }
    // the body starts right after the rule (`\@parboxrestore`: no indentation)
    while matches!(rest.first(), Some(Node::ParBreak | Node::Space)) {
        rest.remove(0);
    }
    // the body is a box of its own, in minipage mode: a list at its top has no \topsep
    let first = rest.iter_mut().find(|n| {
        !matches!(
            n,
            Node::ParBreak | Node::Space | Node::Label(_) | Node::Anchor(_)
        )
    });
    if let Some(Node::Group(g)) = first {
        if let Some(Node::List { opts, .. }) = g.last_mut() {
            opts.no_top = true;
        }
    }
    out.extend(rest);
    out.extend([Node::ParBreak, kern(), rule("0.4pt")]);
    out
}
