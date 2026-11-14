//! Resolution (SPEC §7): the internal fixpoint over page-dependent values.
//!
//! Counter values, labels and the TOC entries are final after the builder (§5.4,
//! §5.5). What depends on layout are page numbers: `\pageref`, the TOC/LOF/LOT page
//! column and `LastPage`. The resolver lays the document out with the page numbers of
//! the previous iteration (none at first) until they are stable, at most
//! [`MAX_ITERATIONS`] times. If they still change, it warns, naming the values that
//! oscillate, and keeps the last iteration (D-005: no `.aux` is ever read).
//!
//! An iteration records the keys of the previous page numbers it read
//! ([`Laid::ref_reads`]). When its own page numbers agree with the previous ones on
//! every key it read, the next iteration would read the same values, so it would lay
//! the document out identically and converge: it is counted but not run.
//!
//! A `\ref` link goes to its label's anchor when the layout placed it. That choice
//! changes no geometry, so an iteration does not read it from the previous page
//! values: it is made at the end ([`Resolved::link_dests`]) with the page values the
//! fixpoint ends with, which, the fixpoint reached, are those the last iteration read.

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
    /// Number of layout iterations to the fixpoint, counting a final confirming
    /// iteration that was known to repeat the previous one and so not run.
    pub iterations: usize,
    /// Number of layout iterations actually run.
    pub layouts: usize,
    /// `true` if the page-dependent values converged.
    pub converged: bool,
    /// The targets of the layout's `\ref` links ([`Laid::link_dests`]): placeholder →
    /// anchor, for the PDF writer.
    pub link_dests: std::collections::HashMap<String, String>,
}

impl Resolved {
    /// The fixpoint's result: `laid`, its links resolved with the page values `refs`
    /// (`None`: its own).
    fn new(
        laid: Laid,
        iterations: usize,
        layouts: usize,
        converged: bool,
        refs: Option<&PageRefs>,
    ) -> Self {
        let refs = refs.unwrap_or(&laid.refs);
        let link_dests = laid
            .link_dests
            .iter()
            .enumerate()
            .map(|(i, (anchor, label))| {
                let to = if refs.contains_key(anchor) {
                    anchor
                } else {
                    label
                };
                (format!("{}{i}", crate::typeset::LINK_DEST), to.clone())
            })
            .collect();
        Resolved {
            laid,
            iterations,
            layouts,
            converged,
            link_dests,
        }
    }
}

/// Lays out `doc` until page references are stable (§7).
pub fn fixpoint(
    doc: &Document,
    ast: &Ast,
    resolver: &dyn FileResolver,
    opts: &LayoutOptions,
) -> Resolved {
    let check = folio_layout::debug_var("FOLIO_DBG_RELAYOUT_CHECK");
    let mut prev: Option<Box<crate::typeset::History>> = None;
    let r = fixpoint_with(MAX_ITERATIONS, |refs| {
        let incremental = prev.is_some();
        let mut laid = Engine::new(doc, ast, resolver, opts.clone(), refs).run_after(prev.take());
        prev = laid.history.take();
        if check && incremental {
            // the incremental iteration must equal one set from the start
            let full = Engine::new(doc, ast, resolver, opts.clone(), refs).run();
            let same = format!("{:?}", laid.pages) == format!("{:?}", full.pages)
                && laid.refs == full.refs
                && laid.ref_reads == full.ref_reads
                && laid.link_dests == full.link_dests
                && laid.diags == full.diags
                && laid.fonts.len() == full.fonts.len();
            eprintln!(
                "relayout check: {}",
                if same { "same" } else { "DIFFERENT" }
            );
        }
        laid
    });
    // the last history is freed on another thread
    let _ = std::thread::Builder::new().spawn(move || drop(prev));
    r
}

/// The fixpoint loop over any layout function (for tests).
pub fn fixpoint_with(max: usize, mut layout: impl FnMut(&PageRefs) -> Laid) -> Resolved {
    let mut refs = PageRefs::new();
    let mut iterations = 0;
    loop {
        iterations += 1;
        let mut laid = layout(&refs);
        if relevant(&laid.refs) == relevant(&refs) {
            return Resolved::new(laid, iterations, iterations, true, None);
        }
        // the layout depends on `refs` only through the keys it read: when the new
        // values agree on those, the next iteration repeats this one and converges
        let repeats = laid
            .ref_reads
            .iter()
            .all(|k| laid.refs.get(k) == refs.get(k));
        if repeats && iterations < max {
            // the skipped iteration would have read this one's page values
            return Resolved::new(laid, iterations + 1, iterations, true, None);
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
            // the last iteration's links, as it read them
            return Resolved::new(laid, iterations, iterations, false, Some(&refs));
        }
        refs = std::mem::take(&mut laid.refs);
        // the discarded layout is freed on another thread while the next one runs (if
        // no thread can be started, the closure and so the layout are dropped here)
        let _ = std::thread::Builder::new().spawn(move || drop(laid));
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

    /// A layout result whose iteration read the previous value of `L:x`.
    fn laid(refs: PageRefs) -> Laid {
        Laid {
            pages: Vec::new(),
            refs,
            ref_reads: ["L:x".to_string()].into(),
            link_dests: Vec::new(),
            fonts: folio_layout::FontStore::new(),
            images: folio_pdf::ImageStore::new(),
            outlines: Vec::new(),
            diags: Vec::new(),
            history: None,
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
    fn s7_fixpoint_skips_an_iteration_that_would_repeat() {
        // a layout that reads `L:x` only: a new `L:y` does not need another run
        let r = fixpoint_with(5, |prev| {
            let mut m = PageRefs::new();
            m.insert("L:x".into(), "1".into());
            m.insert("L:y".into(), prev.len().to_string());
            laid(m)
        });
        assert!(r.converged);
        assert_eq!((r.iterations, r.layouts), (3, 2));
        // the first iteration read a missing `L:x`; nothing it read changed after that
        let r = fixpoint_with(5, |_| {
            let mut m = PageRefs::new();
            m.insert("L:x".into(), "1".into());
            let mut l = laid(m);
            l.ref_reads.clear();
            l
        });
        assert_eq!((r.iterations, r.layouts), (2, 1));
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
