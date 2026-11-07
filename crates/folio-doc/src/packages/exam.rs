//! The `exam` class (SPEC §5.7): `article` with exam.cls's page geometry (`\textwidth`
//! `\paperwidth`−2in, `\textheight` `\paperheight`−2.2in, 1in margins, an empty page
//! style) and its question lists, lowered to `enumerate` lists with exam's labels:
//! `questions` (`1.`, restarted by each environment), `parts` (`(a)`), `subparts`
//! (`i.`), `subsubparts` (`α.`), `choices`/`oneparchoices` (`A.`) and
//! `checkboxes`/`oneparcheckboxes` (`○`). `\question[10]` prints `(10 points)` after the
//! label; `\CorrectChoice` is bold with `\printanswers`. Solutions are printed (in a
//! frame, after "Solution:") only with `\printanswers` or the `answers` option. Header,
//! footer, grading-table and point-total commands are accepted without output.
//!
//! Entry points: `MODULE` (lists, solutions), `lengths` (the page geometry, applied by
//! `build.rs::document_class`, which maps `exam` to `article`); state `b.pkg.exam`;
//! signatures `exam.sig` (it gives `\part` the parts' `o` signature).

use super::{Call, EnvCall, Module};
use crate::build::Builder;
use crate::tree::{BoxKind, FontDecl, Item, ListKind, ListOpts, Node, Series};
use folio_syntax::ast::{ArgShape, ArgValue};
use folio_syntax::{NodeId, NodeKind};

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["exam"],
    commands: &[
        (&["printanswers"], answers_on),
        (&["noprintanswers"], answers_off),
        (
            &[
                "fillin",
                "fillwithlines",
                "fillwithdottedlines",
                "fillwithgrid",
                "makeemptybox",
            ],
            blank,
        ),
        (&["answerline"], answerline),
        (&["fullwidth", "uplevel"], fullwidth),
        (
            &[
                "pointname",
                "pointsname",
                "pointformat",
                "qformat",
                "pointsinmargin",
                "pointsinrightmargin",
                "nopointsinmargin",
                "bracketedpoints",
                "boxedpoints",
                "addpoints",
                "noaddpoints",
                "pointpoints",
                "firstpageheader",
                "runningheader",
                "firstpagefooter",
                "runningfooter",
                "header",
                "footer",
                "firstpageheadrule",
                "runningheadrule",
                "firstpagefootrule",
                "runningfootrule",
                "nofirstpageheadrule",
                "norunningheadrule",
                "nofirstpagefootrule",
                "norunningfootrule",
                "extraheadheight",
                "extrafootheight",
                "gradetable",
                "pointtable",
                "bonusgradetable",
                "bonuspointtable",
                "partialgradetable",
                "partialpointtable",
                "droppoints",
                "droptotalpoints",
                "droppointsatright",
                "unframedsolutions",
                "framedsolutions",
                "shadedsolutions",
                "SolutionEmphasis",
                "CorrectChoiceEmphasis",
                "solutiontitle",
                "checkboxchar",
                "checkedchar",
                "hqword",
                "hpword",
                "hsword",
                "vqword",
                "vpword",
                "vsword",
                "colorsolutionboxes",
                "nocolorsolutionboxes",
                "useslantedhalf",
                "usehorizontalhalf",
                "pointsdroppedatright",
            ],
            super::ignore,
        ),
    ],
    environments: &[
        (&["questions"], questions),
        (&["parts"], parts),
        (&["subparts"], subparts),
        (&["subsubparts"], subsubparts),
        (
            &["choices", "oneparchoices", "checkboxes", "oneparcheckboxes"],
            choices,
        ),
        (
            &[
                "solution",
                "TheSolution",
                "solutionorbox",
                "solutionorlines",
                "solutionordottedlines",
                "solutionorgrid",
            ],
            solution,
        ),
        (&["solutionbox"], solutionbox),
    ],
    ..Module::EMPTY
};

/// exam's state (`b.pkg.exam`).
#[derive(Debug, Default)]
pub(crate) struct ExamState {
    /// `\printanswers`.
    pub(crate) answers: bool,
    /// The `question` counter (`\usecounter{question}`: each `questions` list restarts
    /// it).
    question: u32,
    /// The label of the item being built (`\questionlabel`, `\partlabel`, ..), for
    /// `\answerline`.
    label: String,
}

/// The page geometry of exam.cls for the class `paper` (SPEC §5.7).
pub(crate) fn lengths(paper: &str) -> Vec<(&'static str, String)> {
    let (w, h) = crate::class::paper(paper);
    let inch = folio_layout::Scaled::parse("1in").unwrap_or_default();
    let tw = w - inch.mul_int(2);
    let th = h - inch.xn_over_d(22, 10);
    let pt = |s: folio_layout::Scaled| format!("{}sp", s.0);
    vec![
        ("textwidth", pt(tw)),
        ("textheight", pt(th)),
        ("oddsidemargin", "0pt".into()),
        ("evensidemargin", "0pt".into()),
        ("headheight", "15pt".into()),
        ("headsep", "15pt".into()),
        ("topmargin", "-30pt".into()),
        ("footskip", "29pt".into()),
    ]
}

fn answers_on(b: &mut Builder<'_>, _c: &Call<'_>, _o: &mut Vec<Node>) -> bool {
    b.pkg.exam.answers = true;
    true
}

fn answers_off(b: &mut Builder<'_>, _c: &Call<'_>, _o: &mut Vec<Node>) -> bool {
    b.pkg.exam.answers = false;
    true
}

/// `\fillin`, `\fillwithlines`, `\makeemptybox`: a rule or the space, not the lines.
fn blank(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    if call.name == "fillin" {
        // \fillin[answer][width]: an underline of 1in (the answer with \printanswers)
        let args = &call.cmd.args;
        let answer = match args.first().map(|a| &a.value) {
            Some(ArgValue::Nodes(_)) if b.pkg.exam.answers => b.conv_arg(args.first()),
            _ => Vec::new(),
        };
        out.push(Node::Box {
            kind: BoxKind::Make {
                width: Some(crate::tree::LengthExpr("1in".into())),
                pos: 'c',
            },
            body: answer,
        });
    } else if let Some(h) = b.arg_src(call.cmd.args.last()) {
        if call.name == "makeemptybox" {
            empty_box(h, Vec::new(), out);
        } else {
            // \fillwithlines{h}: the space
            out.push(Node::VSpace {
                len: crate::tree::LengthExpr(h),
                star: false,
            });
        }
    }
    true
}

/// `\do@emptybox{h}`: a frame of `\hsize` around `h` of vertical space, hung from the
/// line it starts (a `\parbox[t]`), `body` (the solution of a `solutionbox` with
/// `\printanswers`) at its top.
fn empty_box(h: String, body: Vec<Node>, out: &mut Vec<Node>) {
    use crate::tree::LengthExpr;
    let mut inner = vec![Node::VSpace {
        len: LengthExpr(format!("{h}-6.8pt")),
        star: true,
    }];
    if !body.is_empty() {
        // the solution overlays the box: it takes no room (`\ht`/`\dp` 0)
        inner.insert(
            0,
            Node::Box {
                kind: BoxKind::Make {
                    width: Some(LengthExpr("0pt".into())),
                    pos: 'l',
                },
                body: vec![Node::Box {
                    kind: BoxKind::Par {
                        width: LengthExpr("\\linewidth-7.6pt".into()),
                        pos: 't',
                        minipage: true,
                    },
                    body,
                }],
            },
        );
    }
    out.push(Node::ParBreak);
    out.push(Node::NoIndent);
    out.push(Node::Box {
        kind: BoxKind::Frame,
        body: vec![Node::Box {
            kind: BoxKind::Par {
                width: LengthExpr("\\linewidth-6.8pt".into()),
                pos: 't',
                minipage: true,
            },
            body: inner,
        }],
    });
    out.push(Node::ParBreak);
}

/// `solutionbox{h}`: the empty box of `h` always; the solution inside it only with
/// `\printanswers`.
fn solutionbox(b: &mut Builder<'_>, e: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    let Some(h) = b.arg_src(e.env.args.first()) else {
        return false;
    };
    let mut body = Vec::new();
    if b.pkg.exam.answers {
        body.push(Node::Group(vec![
            Node::Font(FontDecl::Series(Series::Bold)),
            Node::Text("Solution:".into()),
        ]));
        body.push(Node::Space);
        b.list(&e.env.body, &mut body);
    }
    empty_box(h, body, out);
    true
}

fn fullwidth(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    out.push(Node::ParBreak);
    out.extend(b.conv_arg(call.cmd.args.last()));
    out.push(Node::ParBreak);
    true
}

/// The items of a list body: each starts at one of `starts` (the command, its points
/// and its title), the material before the first is dropped as LaTeX's list does.
fn split(b: &Builder<'_>, ids: &[NodeId], starts: &[&str]) -> Vec<(NodeId, Vec<NodeId>)> {
    let mut items: Vec<(NodeId, Vec<NodeId>)> = Vec::new();
    for &id in ids {
        if b.ast.command_name(id).is_some_and(|n| starts.contains(&n)) {
            items.push((id, Vec::new()));
        } else if let Some(last) = items.last_mut() {
            last.1.push(id);
        }
    }
    items
}

/// The points of `\question[10]`: `(10 points)` (`(1 point)` for one).
fn points(b: &Builder<'_>, cmd: NodeId) -> Option<String> {
    let NodeKind::Command(c) = b.ast.kind(cmd) else {
        return None;
    };
    let a = c
        .args
        .iter()
        .find(|a| matches!(a.shape, ArgShape::Bracket))?;
    let p = b.arg_text(Some(a))?;
    let p = p.trim();
    if p.is_empty() {
        return None;
    }
    let word = if p == "1" { "point" } else { "points" };
    Some(format!("({p}\u{a0}{word})"))
}

/// A list of exam items with the labels of `label` (item number from 1), at the
/// left margin `margin` (exam.cls's `\settowidth{\leftmargin}{..}`).
fn exam_list(
    b: &mut Builder<'_>,
    e: &EnvCall<'_>,
    starts: &[&str],
    margin: &str,
    label: impl Fn(&mut Builder<'_>, u32) -> String,
    out: &mut Vec<Node>,
) {
    let ki = ListKind::Enumerate as usize;
    b.list_depth[ki] += 1;
    b.list_depth[3] += 1;
    let depth = (b.list_depth[ki], b.list_depth[3]);
    let mut items = Vec::new();
    for (n, (cmd, body)) in (1..).zip(split(b, &e.env.body, starts)) {
        let name = b.ast.command_name(cmd).unwrap_or_default().to_string();
        let lab = label(b, n);
        let mut nodes = Vec::new();
        if name == "titledquestion" {
            if let NodeKind::Command(c) = b.ast.kind(cmd) {
                nodes
                    .extend(b.conv_arg(c.args.iter().find(|a| matches!(a.shape, ArgShape::Brace))));
                nodes.push(Node::Space);
            }
        }
        if let Some(p) = points(b, cmd) {
            nodes.push(Node::Text(p));
            nodes.push(Node::Space);
        }
        let mut text = Vec::new();
        let outer = std::mem::replace(&mut b.pkg.exam.label, lab.clone());
        b.list(&body, &mut text);
        b.pkg.exam.label = outer;
        if name == "CorrectChoice" && b.pkg.exam.answers {
            text = vec![Node::Group(
                std::iter::once(Node::Font(FontDecl::Series(Series::Bold)))
                    .chain(text)
                    .collect(),
            )];
        }
        nodes.extend(text);
        items.push(Item {
            label: vec![Node::Text(lab)],
            explicit: true,
            body: nodes,
            indent: None,
        });
    }
    b.list_depth[ki] -= 1;
    b.list_depth[3] -= 1;
    out.push(Node::List {
        kind: ListKind::Enumerate,
        depth,
        items,
        opts: Box::new(ListOpts {
            left_margin: Some(margin.into()),
            inline: e.name.starts_with("onepar"),
            // exam.cls: `\topsep=0pt` in the nested lists
            top_sep: (e.name != "questions").then(|| "0pt".into()),
            ..ListOpts::default()
        }),
    });
}

fn questions(b: &mut Builder<'_>, e: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    // the list's `\usecounter{question}`
    let outer = std::mem::take(&mut b.pkg.exam.question);
    exam_list(
        b,
        e,
        &[
            "question",
            "titledquestion",
            "bonusquestion",
            "bonustitledquestion",
        ],
        "1.778em",
        |b, _| {
            b.pkg.exam.question += 1;
            format!("{}.", b.pkg.exam.question)
        },
        out,
    );
    b.pkg.exam.question = outer;
    true
}

/// `\answerline[answer]`: `\par\nobreak\vskip\answerskip \hfill label~` and a rule of
/// `\answerlinelength` (1in) on the baseline, then `\par` (the answer above the line
/// with `\printanswers`).
fn answerline(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    use crate::tree::LengthExpr;
    let answer = match call.cmd.args.first().map(|a| &a.value) {
        Some(ArgValue::Nodes(_)) if b.pkg.exam.answers => b.conv_arg(call.cmd.args.first()),
        _ => Vec::new(),
    };
    out.push(Node::ParBreak);
    out.push(Node::PageBreak(10_000));
    out.push(Node::VSkip {
        len: LengthExpr("2ex".into()),
        add: false,
    });
    out.push(Node::NoIndent);
    out.push(Node::HFill(1));
    if !b.pkg.exam.label.is_empty() {
        out.push(Node::Text(format!("{}\u{a0}", b.pkg.exam.label)));
    }
    let rule = Node::Rule {
        raise: None,
        width: LengthExpr("1in".into()),
        height: LengthExpr("0.4pt".into()),
    };
    if answer.is_empty() {
        out.push(rule);
    } else {
        out.push(Node::Box {
            kind: BoxKind::Make {
                width: Some(LengthExpr("0pt".into())),
                pos: 'l',
            },
            body: vec![rule],
        });
        out.push(Node::Box {
            kind: BoxKind::Raise(LengthExpr("0.2ex".into())),
            body: vec![Node::Box {
                kind: BoxKind::Make {
                    width: Some(LengthExpr("1in".into())),
                    pos: 'c',
                },
                body: answer,
            }],
        });
    }
    out.push(Node::ParBreak);
    true
}

fn parts(b: &mut Builder<'_>, e: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    let label = |_: &mut Builder<'_>, n: u32| {
        format!("({})", crate::counters::NumStyle::Alph.format(i64::from(n)))
    };
    exam_list(b, e, &["part", "bonuspart"], "2.389em", label, out);
    true
}

fn subparts(b: &mut Builder<'_>, e: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    let label = |_: &mut Builder<'_>, n: u32| {
        format!("{}.", crate::counters::NumStyle::Roman.format(i64::from(n)))
    };
    exam_list(b, e, &["subpart", "bonussubpart"], "1.861em", label, out);
    true
}

fn subsubparts(b: &mut Builder<'_>, e: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    const GREEK: [char; 24] = [
        'α', 'β', 'γ', 'δ', 'ε', 'ζ', 'η', 'θ', 'ι', 'κ', 'λ', 'μ', 'ν', 'ξ', 'ο', 'π', 'ρ', 'σ',
        'τ', 'υ', 'φ', 'χ', 'ψ', 'ω',
    ];
    let label = |_: &mut Builder<'_>, n: u32| {
        let g = GREEK[(n as usize - 1) % GREEK.len()];
        format!("{g}.")
    };
    exam_list(
        b,
        e,
        &["subsubpart", "bonussubsubpart"],
        "1.5em",
        label,
        out,
    );
    true
}

fn choices(b: &mut Builder<'_>, e: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    let boxes = e.name.contains("checkboxes");
    let label = move |_: &mut Builder<'_>, n: u32| {
        if boxes {
            "\u{25EF}".to_string()
        } else {
            format!(
                "{}.",
                crate::counters::NumStyle::AlphUpper.format(i64::from(n))
            )
        }
    };
    exam_list(b, e, &["choice", "CorrectChoice"], "4.306em", label, out);
    true
}

/// A solution: framed, after "Solution:", with `\printanswers` (`TheSolution` always);
/// else the space its optional argument asks for.
fn solution(b: &mut Builder<'_>, e: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    // `TheSolution` is the box the others print through: always printed
    if !b.pkg.exam.answers && e.name != "TheSolution" {
        // the optional argument leaves its space: `\vspace*` (`solution`), an empty box
        // (`solutionorbox`), or the room of the lines, dots or grid
        if let Some(h) = e
            .env
            .args
            .first()
            .filter(|a| matches!(a.value, ArgValue::Nodes(_)))
            .and_then(|a| b.arg_src(Some(a)))
        {
            if e.name == "solutionorbox" {
                empty_box(h, Vec::new(), out);
            } else {
                out.push(Node::ParBreak);
                out.push(Node::VSpace {
                    len: crate::tree::LengthExpr(h),
                    star: true,
                });
            }
        }
        return true;
    }
    let mut body = vec![
        Node::Group(vec![
            Node::Font(FontDecl::Series(Series::Bold)),
            Node::Text("Solution:".into()),
        ]),
        Node::Space,
    ];
    b.list(&e.env.body, &mut body);
    out.push(Node::ParBreak);
    out.push(Node::Box {
        kind: BoxKind::Frame,
        body: vec![Node::Box {
            kind: BoxKind::Par {
                width: crate::tree::LengthExpr("\\linewidth-7.6pt".into()),
                pos: 'c',
                minipage: true,
            },
            body,
        }],
    });
    out.push(Node::ParBreak);
    true
}
