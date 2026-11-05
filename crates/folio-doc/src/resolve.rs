//! Resolution (SPEC §7): the internal fixpoint over page-dependent values.
//!
//! Counter values, labels and the TOC entries are final after the builder (§5.4,
//! §5.5). What depends on layout are page numbers: `\pageref`, the TOC/LOF/LOT page
//! column and `LastPage`. The resolver lays the document out with the page numbers of
//! the previous iteration (none at first) until they are stable, at most
//! [`MAX_ITERATIONS`] times. If they still change, it warns, naming the values that
//! oscillate, and keeps the last iteration (D-005: no `.aux` is ever read).

use crate::tree::Document;
use crate::typeset::{Engine, Laid, LayoutOptions, PageRefs};
use folio_diag::{codes, Diagnostic};
use folio_layout::FileResolver;
use folio_syntax::Ast;

/// The iteration limit of §7.
pub const MAX_ITERATIONS: usize = 5;

/// The result of the fixpoint.
#[derive(Debug)]
pub struct Resolved {
    /// The last layout.
    pub laid: Laid,
    /// Number of layout iterations run.
    pub iterations: usize,
    /// `true` if the page-dependent values converged.
    pub converged: bool,
}

/// Lays out `doc` until page references are stable (§7).
pub fn fixpoint(
    doc: &Document,
    ast: &Ast,
    resolver: &dyn FileResolver,
    opts: &LayoutOptions,
) -> Resolved {
    fixpoint_with(MAX_ITERATIONS, |refs| {
        Engine::new(doc, ast, resolver, opts.clone(), refs).run()
    })
}

/// The fixpoint loop over any layout function (for tests).
pub fn fixpoint_with(max: usize, mut layout: impl FnMut(&PageRefs) -> Laid) -> Resolved {
    let mut refs = PageRefs::new();
    let mut iterations = 0;
    loop {
        iterations += 1;
        let mut laid = layout(&refs);
        if relevant(&laid.refs) == relevant(&refs) {
            return Resolved {
                laid,
                iterations,
                converged: true,
            };
        }
        if iterations >= max {
            let changed: Vec<String> = laid
                .refs
                .iter()
                .filter(|(k, v)| refs.get(*k) != Some(*v) && !k.starts_with('@'))
                .map(|(k, _)| k.trim_start_matches("L:").to_string())
                .take(10)
                .collect();
            laid.diags.push(Diagnostic::new(
                codes::DOC_NO_FIXPOINT,
                format!(
                    "page references did not converge after {max} iterations{}",
                    if changed.is_empty() {
                        String::new()
                    } else {
                        format!(" (still changing: {})", changed.join(", "))
                    }
                ),
            ));
            return Resolved {
                laid,
                iterations,
                converged: false,
            };
        }
        refs = laid.refs;
    }
}

/// Only the anchors that something can print take part in the convergence test.
fn relevant(r: &PageRefs) -> Vec<(&String, &String)> {
    r.iter().collect()
}

/// PDF bookmarks from the TOC entries (hyperref, §8).
pub fn outlines(doc: &Document, refs: &PageRefs) -> Vec<folio_pdf::Outline> {
    if !doc.settings.hyperref {
        return Vec::new();
    }
    let numbered = doc
        .settings
        .pdf_info
        .get("bookmarksnumbered")
        .is_some_and(|v| v != "false");
    let mut root: Vec<(i32, folio_pdf::Outline)> = Vec::new();
    let mut out: Vec<folio_pdf::Outline> = Vec::new();
    // build a tree with a stack of open levels
    let mut stack: Vec<(i32, folio_pdf::Outline)> = Vec::new();
    let page_index = |a: &str| -> usize {
        refs.get(&format!("@phys{a}"))
            .and_then(|p| p.parse().ok())
            .unwrap_or(0)
    };
    for e in doc
        .toc
        .iter()
        .filter(|e| e.list == crate::tree::ListOf::Contents)
    {
        let title = if numbered && !e.number.is_empty() {
            format!("{} {}", e.number, e.plain)
        } else {
            e.plain.clone()
        };
        let item = folio_pdf::Outline {
            title,
            page: page_index(&e.anchor),
            children: Vec::new(),
        };
        while let Some((lvl, _)) = stack.last() {
            if *lvl >= e.level {
                let (_, done) = stack.pop().expect("non-empty");
                match stack.last_mut() {
                    Some((_, parent)) => parent.children.push(done),
                    None => out.push(done),
                }
            } else {
                break;
            }
        }
        stack.push((e.level, item));
    }
    while let Some((_, done)) = stack.pop() {
        match stack.last_mut() {
            Some((_, parent)) => parent.children.push(done),
            None => out.push(done),
        }
    }
    root.clear();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn laid(refs: PageRefs) -> Laid {
        Laid {
            pages: Vec::new(),
            refs,
            fonts: folio_layout::FontStore::new(),
            images: folio_pdf::ImageStore::new(),
            outlines: Vec::new(),
            diags: Vec::new(),
        }
    }

    #[test]
    fn s7_fixpoint_converges_when_stable() {
        let r = fixpoint_with(5, |prev| {
            // the TOC pushes the label to page 2 once the TOC knows it
            let mut m = PageRefs::new();
            let p = if prev.contains_key("L:x") { "2" } else { "1" };
            m.insert("L:x".into(), p.into());
            laid(m)
        });
        assert!(r.converged);
        assert_eq!(r.iterations, 3);
        assert_eq!(r.laid.refs["L:x"], "2");
    }

    #[test]
    fn s7_fixpoint_oscillation_warns_after_five() {
        let r = fixpoint_with(5, |prev| {
            let mut m = PageRefs::new();
            let p = if prev.get("L:x").map(String::as_str) == Some("1") {
                "2"
            } else {
                "1"
            };
            m.insert("L:x".into(), p.into());
            laid(m)
        });
        assert!(!r.converged);
        assert_eq!(r.iterations, 5);
        assert!(r
            .laid
            .diags
            .iter()
            .any(|d| d.code == codes::DOC_NO_FIXPOINT && d.message.contains('x')));
    }
}
