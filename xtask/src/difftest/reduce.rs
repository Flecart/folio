//! Delta debugging for `cargo xtask difftest --reduce`: shrink a mismatching document
//! while the mismatch (its class) persists.
//!
//! [`ddmin`] is Zeller's minimising delta debugging over a list of units, with the
//! predicate supplied by the caller (`mod.rs`: compile both, compare, same class).
//! [`reduce_doc`] applies it to a generated document in phases, repeated until nothing
//! changes: the body's blank-line-separated blocks, then the body's lines, then the
//! preamble's lines (never the `% difftest` header, `\documentclass`, `\raggedbottom`
//! or `\flushbottom`). Deleting a line
//! can break an environment; the reference then has TeX errors and the predicate is
//! false, so such candidates are simply rejected.
//!
//! Does not own: the predicate (`mod.rs`), the comparison (`compare.rs`).

/// A predicate over candidate documents, called from several threads.
pub type Test<'a> = &'a (dyn Fn(&str) -> bool + Sync);

/// Minimise `units` while `test` holds (it holds for the input). The candidates of one
/// round (the complements of the chunks) are tried `jobs` at a time in parallel; the
/// first that holds, in order, is taken, so the result does not depend on timing.
pub fn ddmin(
    mut units: Vec<String>,
    jobs: usize,
    test: &(dyn Fn(&[String]) -> bool + Sync),
) -> Vec<String> {
    let mut n = 2;
    while units.len() >= 2 {
        let chunk = units.len().div_ceil(n).max(1);
        let cands: Vec<Vec<String>> = (0..units.len())
            .step_by(chunk)
            .map(|i| {
                units[..i]
                    .iter()
                    .chain(units[(i + chunk).min(units.len())..].iter())
                    .cloned()
                    .collect::<Vec<String>>()
            })
            .filter(|c| !c.is_empty())
            .collect();
        let mut found = None;
        for batch in cands.chunks(jobs.max(1)) {
            let ok: Vec<bool> = std::thread::scope(|s| {
                let hs: Vec<_> = batch.iter().map(|c| s.spawn(|| test(c))).collect();
                hs.into_iter().map(|h| h.join().unwrap_or(false)).collect()
            });
            if let Some(i) = ok.iter().position(|b| *b) {
                found = Some(batch[i].clone());
                break;
            }
        }
        if let Some(c) = found {
            units = c;
            n = (n - 1).max(2);
        } else {
            if chunk == 1 {
                break;
            }
            n = (n * 2).min(units.len());
        }
    }
    units
}

/// A document split into its fixed head (header comment and `\documentclass`), the
/// rest of the preamble, and the body.
struct Parts {
    head: Vec<String>,
    pre: Vec<String>,
    body: String,
}

fn split(tex: &str) -> Option<Parts> {
    let (pre, rest) = tex.split_once("\\begin{document}\n")?;
    let body = rest.rsplit_once("\\end{document}")?.0.to_string();
    let mut head = Vec::new();
    let mut lines = Vec::new();
    for l in pre.lines() {
        // the page-bottom setting decides whether a difference spreads over the column
        // (flushbottom), so it is never deleted
        if (lines.is_empty() && (l.starts_with('%') || l.starts_with("\\documentclass")))
            || l == "\\raggedbottom"
            || l == "\\flushbottom"
        {
            head.push(l.to_string());
        } else {
            lines.push(l.to_string());
        }
    }
    Some(Parts {
        head,
        pre: lines,
        body,
    })
}

fn join(head: &[String], pre: &[String], body: &str) -> String {
    let mut s = String::new();
    for l in head.iter().chain(pre) {
        s.push_str(l);
        s.push('\n');
    }
    format!(
        "{s}\\begin{{document}}\n{}\n\\end{{document}}\n",
        body.trim_end()
    )
}

/// Shrink `tex` while `test` holds; returns the smallest document found.
pub fn reduce_doc(tex: &str, jobs: usize, test: Test<'_>) -> String {
    let Some(mut p) = split(tex) else {
        return tex.to_string();
    };
    loop {
        let before = join(&p.head, &p.pre, &p.body);
        let (head, pre) = (p.head.clone(), p.pre.clone());
        // body blocks
        let blocks: Vec<String> = p
            .body
            .split("\n\n")
            .filter(|b| !b.trim().is_empty())
            .map(str::to_string)
            .collect();
        let blocks = ddmin(blocks, jobs, &|bs| {
            test(&join(&head, &pre, &bs.join("\n\n")))
        });
        p.body = blocks.join("\n\n");
        // body lines (block boundaries kept as empty lines)
        let lines: Vec<String> = p.body.split('\n').map(str::to_string).collect();
        let lines = ddmin(lines, jobs, &|ls| test(&join(&head, &pre, &ls.join("\n"))));
        p.body = lines.join("\n");
        // preamble lines
        if !p.pre.is_empty() {
            let body = p.body.clone();
            let keep = |ls: &[String]| test(&join(&head, ls, &body));
            if keep(&[]) {
                p.pre.clear();
            } else {
                p.pre = ddmin(p.pre.clone(), jobs, &keep);
            }
        }
        let after = join(&p.head, &p.pre, &p.body);
        if after == before {
            return after;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC §9.2: the reducer keeps exactly what the predicate needs.
    #[test]
    fn s9_2_ddmin_finds_the_needed_units() {
        let units: Vec<String> = (0..20).map(|i| i.to_string()).collect();
        let out = ddmin(units, 4, &|u| {
            u.contains(&"3".to_string()) && u.contains(&"17".to_string())
        });
        assert_eq!(out, ["3", "17"]);
        let tex = "% difftest area=x seed=1 cols=1\n\\documentclass{article}\n\\usepackage{a}\n\\usepackage{b}\n\\begin{document}\nP1q x\n\nP2q y\nP3q z\n\nP4q w\n\\end{document}\n";
        let out = reduce_doc(tex, 3, &|t| t.contains("P3q") && t.contains("{b}"));
        assert_eq!(
            out,
            "% difftest area=x seed=1 cols=1\n\\documentclass{article}\n\\usepackage{b}\n\\begin{document}\nP3q z\n\\end{document}\n"
        );
    }
}
