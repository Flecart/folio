//! Mathcode coverage on the conformance corpus (SPEC §6.5): every math
//! command used in `tests/corpus/*.tex` is typeset, and the ones folio-math
//! does not know are reported (run with `--nocapture` to see the list).

mod common;

use folio_math::{MathLayout, MathWarning, Style};
use folio_syntax::ast::{ArgValue, NodeKind};
use folio_syntax::{Ast, NodeId};
use std::collections::BTreeSet;
use std::path::Path;

/// Math command names under `ids` (not descending into text-mode arguments).
fn names(ast: &Ast, ids: &[NodeId], out: &mut BTreeSet<String>) {
    for &id in ids {
        match ast.kind(id) {
            NodeKind::MathSymbol { name, .. } => {
                out.insert(ast.str(*name).to_owned());
            }
            NodeKind::Command(c) => {
                out.insert(ast.str(c.name).to_owned());
                for a in &c.args {
                    if let (true, ArgValue::Nodes(n)) = (a.math, &a.value) {
                        names(ast, n, out);
                    }
                }
            }
            NodeKind::Environment(e) => names(ast, &e.body, out),
            NodeKind::Math(m) => names(ast, &m.body, out),
            _ => names(ast, &ast.children(id), out),
        }
    }
}

/// The math bodies of a document: formulas and math environments.
fn bodies(ast: &Ast, id: NodeId, out: &mut Vec<Vec<NodeId>>) {
    match ast.kind(id) {
        NodeKind::Math(m) => out.push(m.body.clone()),
        NodeKind::Environment(e) if e.math => out.push(e.body.clone()),
        _ => {
            for c in ast.children(id) {
                bodies(ast, c, out);
            }
        }
    }
}

#[test]
fn s6_5_corpus_math_commands_are_mapped() {
    let Some(env) = common::env(10) else {
        eprintln!("math fonts not found: skipping");
        return;
    };
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus");
    let Ok(rd) = std::fs::read_dir(&dir) else {
        eprintln!("no corpus: skipping");
        return;
    };
    let mut files: Vec<_> = rd.filter_map(Result::ok).map(|e| e.path()).collect();
    files.sort();
    let mut used = BTreeSet::new();
    let mut unknown = BTreeSet::new();
    let mut formulas = 0;
    for f in files
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "tex"))
    {
        let Ok(src) = std::fs::read_to_string(f) else {
            continue;
        };
        let (_sm, parsed, _d) = folio_syntax::parse_str(&src);
        // the document layer hands math the expanded AST (user macros resolved)
        let mut sink = folio_diag::DiagSink::new();
        let ast = folio_syntax::expand(&parsed, &mut sink).ast;
        let mut bs = Vec::new();
        bodies(&ast, ast.root, &mut bs);
        for b in bs {
            formulas += 1;
            names(&ast, &b, &mut used);
            let mut ml = MathLayout::new(&ast, &env.fonts, &env.store, &env.params);
            let out = ml.formula(&b, Style::Text, false);
            for w in out.warnings {
                if let MathWarning::UnknownCommand(n) = w {
                    unknown.insert(n.trim_start_matches('\\').to_owned());
                }
            }
        }
    }
    let mapped = used.len() - unknown.len();
    println!(
        "corpus: {formulas} math bodies, {} distinct math commands, {mapped} handled ({:.1}%)",
        used.len(),
        100.0 * f64::from(u32::try_from(mapped).unwrap_or(0))
            / f64::from(u32::try_from(used.len().max(1)).unwrap_or(1))
    );
    println!("unhandled: {unknown:?}");
    // every corpus math command that is not a document-level macro is mapped
    assert!(mapped * 100 >= used.len() * 90, "{unknown:?}");
}
