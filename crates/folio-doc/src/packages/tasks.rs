//! tasks (SPEC §5.3, §5.8): `\begin{tasks}[options](n)` with `\task` items set in `n`
//! columns, row by row, as the package's coffins do: each item a box of the column
//! width holding its label (`\alph*)` by default, left in a box of `label-width` 11pt,
//! `label-offset` .3333em before the text) and its text in a top-aligned paragraph box
//! indented by `item-indent` 2.5em; `\topsep` above and below the rows (`before-skip`,
//! `after-skip`), the outer `\itemsep` between them (`after-item-skip`). Options read:
//! `label`, `label-width`, `label-offset`, `item-indent`, `column-sep`, `start`,
//! `style=itemize|enumerate`; `\task[label]` and `\task*`/`\task!` (rest of the row, a
//! full row). The expl3 `.sty` is not executed. Not modelled: `\settasks`,
//! `\NewTasksEnvironment`, `resume`, `label-format`/`item-format`, `label-align`, and
//! the unindented paragraph that continues after the environment (`\@endpe`).

use super::api::prelude::*;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["tasks"],
    commands: &[(
        &["settasks", "NewTasksEnvironment", "startnewitemline"],
        ignore,
    )],
    environments: &[(&["tasks"], tasks)],
    signatures: SIGNATURES,
    ..Module::EMPTY
};

/// `signatures/tasks.sig`, generated from here
/// (`FOLIO_REGEN_SIGS=1 cargo test -p folio-doc --lib s5_8_module_signatures`):
/// one line per command or `{environment}`, its xparse signature and flags
/// (`folio-syntax/src/sigtable.rs`).
const SIGNATURES: &str = r"\task  t! t* o @targ=all
\settasks  m @targ=1
\NewTasksEnvironment  o m o d() @targ=1
\startnewitemline  -
{tasks}  o d()
";

/// One `\task`: its label (`None`: the counter's), width in columns, its body.
struct Task {
    label: Option<Vec<Node>>,
    span: Span1,
    body: Vec<Node>,
}

/// How many columns a task takes: one, the rest of the row (`\task*`), a whole row
/// (`\task!`).
#[derive(Clone, Copy, PartialEq)]
enum Span1 {
    One,
    Rest,
    Row,
}

/// The counter label of task `n` for the label template (`\alph*)`, `(\roman*)`, ..).
fn counter_label(tpl: &str, n: i64) -> String {
    let style = |s: &str| -> String {
        match s {
            "alph" => crate::counters::NumStyle::Alph.format(n),
            "Alph" => crate::counters::NumStyle::AlphUpper.format(n),
            "roman" => crate::counters::NumStyle::Roman.format(n),
            "Roman" => crate::counters::NumStyle::RomanUpper.format(n),
            _ => n.to_string(),
        }
    };
    for s in ["alph", "Alph", "roman", "Roman", "arabic"] {
        let pat = format!("\\{s}*");
        if let Some(i) = tpl.find(&pat) {
            return format!("{}{}{}", &tpl[..i], style(s), &tpl[i + pat.len()..]);
        }
    }
    tpl.to_string()
}

fn tasks(b: &mut Builder<'_>, e: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    let opts = e.keyval(b, 0);
    let cols: usize = e
        .text(b, 1)
        .and_then(|t| t.trim().parse().ok())
        .filter(|&n: &usize| n > 0)
        .unwrap_or(1);
    let mut tpl = String::from("\\alph*)");
    let mut label_width = "11pt".to_string();
    let mut label_offset = ".3333em".to_string();
    let mut indent = "2.5em".to_string();
    let mut col_sep = "0pt".to_string();
    let mut start: i64 = 1;
    let mut bullet = false;
    for (k, v) in &opts {
        match k.as_str() {
            "label" => tpl.clone_from(v),
            "label-width" => label_width.clone_from(v),
            "label-offset" => label_offset.clone_from(v),
            "item-indent" => indent.clone_from(v),
            "column-sep" => col_sep.clone_from(v),
            "start" => start = v.trim().parse().unwrap_or(1),
            "style" if v == "itemize" => {
                bullet = true;
                label_width = "1.125em".into();
            }
            "style" if v == "enumerate" => tpl = "\\arabic*.".into(),
            _ => {}
        }
    }
    // the items: each starts at a `\task`, the material before the first is dropped
    let mut items: Vec<Task> = Vec::new();
    let mut pending: Vec<NodeId1> = Vec::new();
    let flush = |b: &mut Builder<'_>, items: &mut Vec<Task>, pending: &mut Vec<NodeId1>| {
        if let Some(last) = items.last_mut() {
            let mut body = Vec::new();
            b.list(pending, &mut body);
            last.body = body;
        }
        pending.clear();
    };
    for &id in &e.env.body {
        if b.ast.command_name(id) == Some("task") {
            flush(b, &mut items, &mut pending);
            let folio_syntax::NodeKind::Command(cmd) = b.ast.kind(id) else {
                continue;
            };
            let c = call_of(b, id, cmd);
            let span = if c.star(0) {
                Span1::Row
            } else if c.star(1) {
                Span1::Rest
            } else {
                Span1::One
            };
            let label = c.given(2).then(|| c.content(b, 2));
            items.push(Task {
                label,
                span,
                body: Vec::new(),
            });
        } else {
            pending.push(id);
        }
    }
    flush(b, &mut items, &mut pending);
    // the rows
    let n = i32::try_from(cols).unwrap_or(1);
    let factor = |k: usize| format!("{:.5}", k as f64 / f64::from(n));
    let mut rows: Vec<Vec<(Task, usize)>> = Vec::new();
    let mut col = 0usize;
    let mut number = start;
    let mut labelled: Vec<(Task, usize)> = Vec::new();
    for mut t in items {
        if t.label.is_none() {
            t.label = Some(vec![Node::Text(if bullet {
                "\u{2022}".into()
            } else {
                counter_label(&tpl, number)
            })]);
            number += 1;
        }
        let width = match t.span {
            Span1::One => 1,
            Span1::Rest => cols - col,
            Span1::Row => {
                if col > 0 {
                    rows.push(std::mem::take(&mut labelled));
                    col = 0;
                }
                cols
            }
        };
        labelled.push((t, width));
        col += width;
        if col >= cols {
            rows.push(std::mem::take(&mut labelled));
            col = 0;
        }
    }
    if !labelled.is_empty() {
        rows.push(labelled);
    }
    let len = |s: String| LengthExpr(s);
    // `\topsep` and `\itemsep` where the environment starts: the first-level list
    // values (`\@listI`; inside a list, its level's) of the class size
    let depth = b.list_depth[3].clamp(1, 6);
    let lp = crate::class::list_params(b.class.size, depth);
    let pt = |x: folio_layout::Scaled| f64::from(x.0) / 65536.0;
    let skip = |g: folio_layout::Glue| {
        format!(
            "{:.5}pt plus {:.5}pt minus {:.5}pt",
            pt(g.width),
            pt(g.stretch),
            pt(g.shrink)
        )
    };
    let (top_sep, item_sep) = (skip(lp.top_sep), skip(lp.item_sep));
    let mut nodes = vec![Node::SetLength {
        name: "parskip".into(),
        value: len("0pt".into()),
        add: false,
    }];
    nodes.push(Node::ParBreak);
    nodes.push(Node::VSkip {
        len: len(top_sep.clone()),
        add: true,
    });
    let nrows = rows.len();
    for (ri, row) in rows.into_iter().enumerate() {
        nodes.push(Node::NoIndent);
        for (t, width) in row {
            let w = format!("{}\\linewidth", factor(width));
            let text_w = format!("{w}-{indent}");
            let label = t.label.unwrap_or_default();
            nodes.push(Node::Box {
                kind: BoxKind::Make {
                    width: Some(len(w)),
                    pos: 'l',
                },
                body: vec![
                    Node::HSpace {
                        len: len(format!("{indent}-{label_offset}-{label_width}")),
                        star: true,
                    },
                    Node::Box {
                        kind: BoxKind::Make {
                            width: Some(len(label_width.clone())),
                            pos: 'l',
                        },
                        body: label,
                    },
                    Node::HSpace {
                        len: len(label_offset.clone()),
                        star: true,
                    },
                    Node::Box {
                        kind: BoxKind::Par {
                            width: len(text_w),
                            pos: 't',
                            minipage: false,
                        },
                        body: t.body,
                    },
                ],
            });
        }
        nodes.push(Node::ParBreak);
        if ri + 1 < nrows {
            nodes.push(Node::VSkip {
                len: len(item_sep.clone()),
                add: false,
            });
        }
    }
    nodes.push(Node::VSkip {
        len: len(top_sep.clone()),
        add: true,
    });
    out.push(Node::Group(nodes));
    out.push(Node::ParBreak);
    true
}

type NodeId1 = folio_syntax::NodeId;

#[cfg(test)]
mod tests {
    use crate::testing::compile_body;

    /// SPEC §5.3: `tasks(3)` sets its items `a)`, `b)`, `c)` on one row and neither its
    /// column count nor its `\task`s appear as text.
    #[test]
    fn s5_3_tasks_columns() {
        let c = compile_body(
            "tasks",
            r"\begin{tasks}(3)\task one \task two \task three\end{tasks}",
        );
        assert!(c.codes().is_empty(), "{:?}", c.codes());
        if let Some(t) = c.text() {
            assert!(t.contains("a)") && t.contains("c)"), "{t}");
            assert!(!t.contains("(3)"), "{t}");
        }
    }

    /// The label template's counter.
    #[test]
    fn s5_3_tasks_labels() {
        assert_eq!(super::counter_label("\\alph*)", 2), "b)");
        assert_eq!(super::counter_label("(\\roman*)", 3), "(iii)");
        assert_eq!(super::counter_label("\\arabic*.", 4), "4.");
    }
}
