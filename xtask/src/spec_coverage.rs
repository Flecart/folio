//! `cargo xtask spec-coverage`: which SPEC.md sections have tests.
//!
//! Sections come from `spec/SPEC.md`: `## §n Title` / `### §n.m Title` headings and
//! `**§n.m Title.**` markers. A test traces to a section by either
//! * its name: `fn s2_4_blank_lines_make_parbreak` (→ §2.4) or `fn s7_fixpoint_...` (→ §7);
//! * a comment `// SPEC §2.4` (several allowed: `// SPEC §2.4, §2.5`). A comment counts
//!   only in test context: files under a `tests/` directory, or after a `#[cfg(test)]`
//!   line in the file. That keeps implementation comments such as
//!   `// SPEC §2.4: collapse whitespace` from counting as coverage.
//!
//! Scanned: `*.rs` under `crates/` and `tests/` (not `xtask/` or `fuzz/`). It also fails when
//! two rows of `spec/DEVIATIONS.md` share a `D-` number (parallel work picking the same one).

use std::collections::BTreeMap;
use std::path::Path;

use crate::util::{self, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    /// `"2"` or `"2.4"`.
    pub id: String,
    pub title: String,
}

impl Section {
    fn is_sub(&self) -> bool {
        self.id.contains('.')
    }
    fn top(&self) -> &str {
        self.id.split('.').next().unwrap_or(&self.id)
    }
}

/// Parse `§n` / `§n.m` at the start of `s`, returning the id and the rest.
fn parse_id(s: &str) -> Option<(String, &str)> {
    let s = s.strip_prefix('§')?;
    let n = s.bytes().take_while(u8::is_ascii_digit).count();
    if n == 0 {
        return None;
    }
    let (major, rest) = s.split_at(n);
    if let Some(r) = rest.strip_prefix('.') {
        let m = r.bytes().take_while(u8::is_ascii_digit).count();
        if m > 0 {
            return Some((format!("{major}.{}", &r[..m]), &r[m..]));
        }
    }
    Some((major.to_string(), rest))
}

pub fn parse_spec(text: &str) -> Vec<Section> {
    let mut out = Vec::new();
    for line in text.lines() {
        if let Some(h) = line
            .strip_prefix("## ")
            .or_else(|| line.strip_prefix("### "))
        {
            if let Some((id, rest)) = parse_id(h.trim_start()) {
                out.push(Section {
                    id,
                    title: rest.trim().to_string(),
                });
            }
        } else if let Some(m) = line.strip_prefix("**") {
            if let Some((id, rest)) = parse_id(m) {
                if id.contains('.') {
                    let title = rest
                        .split("**")
                        .next()
                        .unwrap_or("")
                        .trim()
                        .trim_end_matches('.');
                    out.push(Section {
                        id,
                        title: title.to_string(),
                    });
                }
            }
        }
    }
    out
}

/// One place where a test references a section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub id: String,
    pub location: String,
}

/// `s2_4_foo` → `2.4`, `s7_fixpoint` → `7`.
fn id_from_test_name(name: &str) -> Option<String> {
    let s = name.strip_prefix('s')?;
    let a = s.bytes().take_while(u8::is_ascii_digit).count();
    if a == 0 {
        return None;
    }
    let (major, rest) = s.split_at(a);
    let rest = rest.strip_prefix('_')?;
    let b = rest.bytes().take_while(u8::is_ascii_digit).count();
    if b > 0 && rest[b..].starts_with('_') {
        Some(format!("{major}.{}", &rest[..b]))
    } else if b == 0 && !rest.is_empty() {
        Some(major.to_string())
    } else {
        None
    }
}

pub fn scan_source(text: &str, file: &str, in_tests_dir: bool) -> Vec<Hit> {
    let mut hits = Vec::new();
    let mut test_ctx = in_tests_dir;
    for (i, line) in text.lines().enumerate() {
        let loc = || format!("{file}:{}", i + 1);
        if line.contains("#[cfg(test)]") {
            test_ctx = true;
        }
        // Test names.
        let mut rest = line;
        while let Some(pos) = rest.find("fn ") {
            let before_ok = pos == 0 || !rest.as_bytes()[pos - 1].is_ascii_alphanumeric();
            let after = &rest[pos + 3..];
            let name: String = after
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if before_ok {
                if let Some(id) = id_from_test_name(&name) {
                    hits.push(Hit {
                        id,
                        location: loc(),
                    });
                }
            }
            rest = &after[name.len()..];
        }
        // `SPEC §x.y[, §z]` comments.
        if test_ctx {
            let mut rest = line;
            while let Some(pos) = rest.find("SPEC §") {
                let mut s = &rest[pos + "SPEC ".len()..];
                while let Some((id, r)) = parse_id(s) {
                    hits.push(Hit {
                        id,
                        location: loc(),
                    });
                    s = r.trim_start_matches([',', ' ', '/']);
                    s = s.strip_prefix("and ").unwrap_or(s);
                }
                rest = s;
            }
        }
    }
    hits
}

fn scan_tree(root: &Path) -> Vec<Hit> {
    let mut hits = Vec::new();
    for dir in ["crates", "tests"] {
        for f in util::walk(&root.join(dir), &|p| {
            p.extension().is_some_and(|e| e == "rs")
        }) {
            let Ok(text) = std::fs::read_to_string(&f) else {
                continue;
            };
            let rel = util::rel(&f);
            let in_tests = f
                .strip_prefix(root)
                .is_ok_and(|r| r.components().any(|c| c.as_os_str() == "tests"));
            hits.extend(scan_source(&text, &rel, in_tests));
        }
    }
    hits
}

/// Result of matching hits to sections.
#[derive(Debug)]
pub struct Coverage {
    /// Leaf sections (subsections, or top-level sections without subsections) and their hits.
    pub rows: Vec<(Section, Vec<String>)>,
    /// References to sections that don't exist in the spec.
    pub dangling: Vec<Hit>,
}

impl Coverage {
    pub fn covered(&self) -> usize {
        self.rows.iter().filter(|r| !r.1.is_empty()).count()
    }
    pub fn percent(&self) -> f64 {
        if self.rows.is_empty() {
            100.0
        } else {
            100.0 * self.covered() as f64 / self.rows.len() as f64
        }
    }
}

pub fn compute(sections: &[Section], hits: &[Hit]) -> Coverage {
    let mut by_id: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut dangling = Vec::new();
    for h in hits {
        if sections.iter().any(|s| s.id == h.id) {
            by_id
                .entry(h.id.as_str())
                .or_default()
                .push(h.location.clone());
        } else {
            dangling.push(h.clone());
        }
    }
    let mut rows = Vec::new();
    for s in sections {
        let has_subs = !s.is_sub() && sections.iter().any(|t| t.is_sub() && t.top() == s.id);
        if has_subs {
            // A test naming only `§n` of a section with subsections is counted under the
            // first subsection-less fallback: we list it as a pseudo-row so it is visible.
            if let Some(locs) = by_id.get(s.id.as_str()) {
                rows.push((
                    Section {
                        id: s.id.clone(),
                        title: format!("{} (whole section)", s.title),
                    },
                    locs.clone(),
                ));
            }
            continue;
        }
        rows.push((
            s.clone(),
            by_id.get(s.id.as_str()).cloned().unwrap_or_default(),
        ));
    }
    Coverage { rows, dangling }
}

fn parse_percent(s: &str) -> Result<f64> {
    s.trim_end_matches('%')
        .parse::<f64>()
        .map_err(|_| format!("bad percentage `{s}`"))
}

/// The first deviation id (`D-042`) that starts two rows of the DEVIATIONS.md table.
fn duplicate_deviation(text: &str) -> Option<String> {
    let mut seen = std::collections::BTreeSet::new();
    text.lines()
        .filter_map(|l| l.strip_prefix("| D-")?.split_once(' ').map(|(n, _)| n))
        .find(|n| !seen.insert(*n))
        .map(|n| format!("D-{n}"))
}

pub fn main(args: &[String]) -> Result<()> {
    let mut fail_under = None;
    let mut verbose = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--fail-under" => {
                fail_under = Some(parse_percent(
                    it.next().ok_or("--fail-under needs a value")?,
                )?);
            }
            s if s.starts_with("--fail-under=") => {
                fail_under = Some(parse_percent(&s["--fail-under=".len()..])?);
            }
            "-v" | "--verbose" => verbose = true,
            other => return Err(format!("spec-coverage: unknown argument `{other}`")),
        }
    }
    let root = util::root();
    let spec_path = root.join("spec/SPEC.md");
    let spec = std::fs::read_to_string(&spec_path)
        .map_err(|e| format!("cannot read {}: {e}", spec_path.display()))?;
    let sections = parse_spec(&spec);
    let deviations = std::fs::read_to_string(root.join("spec/DEVIATIONS.md"))
        .map_err(|e| format!("cannot read spec/DEVIATIONS.md: {e}"))?;
    if let Some(d) = duplicate_deviation(&deviations) {
        return Err(format!(
            "spec/DEVIATIONS.md: `{d}` is used twice (parallel work took the same number; \
             renumber the newer one and its references)"
        ));
    }
    let hits = scan_tree(&root);
    let cov = compute(&sections, &hits);

    println!("{:<6} {:<42} {:>5}  first test", "§", "title", "tests");
    println!("{}", "-".repeat(80));
    for (s, locs) in &cov.rows {
        let title: String = s.title.chars().take(42).collect();
        let first = locs.first().map_or("MISSING", String::as_str);
        println!("{:<6} {title:<42} {:>5}  {first}", s.id, locs.len());
        if verbose {
            for l in locs.iter().skip(1) {
                println!("{:<56}{l}", "");
            }
        }
    }
    let missing: Vec<&str> = cov
        .rows
        .iter()
        .filter(|r| r.1.is_empty())
        .map(|r| r.0.id.as_str())
        .collect();
    println!(
        "\nspec coverage: {}/{} sections have tests ({:.0}%)",
        cov.covered(),
        cov.rows.len(),
        cov.percent()
    );
    if !missing.is_empty() {
        println!("untested: §{}", missing.join(", §"));
    }
    for d in &cov.dangling {
        println!(
            "warning: {} references §{}, which is not in spec/SPEC.md",
            d.location, d.id
        );
    }
    if let Some(min) = fail_under {
        if cov.percent() + 1e-9 < min {
            return Err(format!(
                "spec coverage {:.1}% is below --fail-under {min}%",
                cov.percent()
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_deviation_ids_are_found() {
        let t = "| D-001 | a |\n| D-002 | b |\n| D-002 | c |\n";
        assert_eq!(duplicate_deviation(t).as_deref(), Some("D-002"));
        assert_eq!(duplicate_deviation("| D-001 | a |\n| D-002 | b |\n"), None);
    }

    const SPEC: &str = "## §0 Goals\n\n## §2 Lexical structure\n\n\
        **§2.1 Encoding.** Source is UTF-8.\n**§2.4 Whitespace.** After...\n\
        ## §7 Resolution (multi-pass)\n";

    #[test]
    fn parses_headings_and_markers() {
        let s = parse_spec(SPEC);
        let ids: Vec<&str> = s.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["0", "2", "2.1", "2.4", "7"]);
        assert_eq!(s[2].title, "Encoding");
        assert_eq!(s[4].title, "Resolution (multi-pass)");
    }

    #[test]
    fn parses_level_three_headings() {
        let s = parse_spec(
            "## §7 Resolution
### §7.1 Bibliography (BibTeX)
",
        );
        let ids: Vec<&str> = s.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["7", "7.1"]);
        assert_eq!(s[1].title, "Bibliography (BibTeX)");
    }

    #[test]
    fn test_names_map_to_sections() {
        assert_eq!(
            id_from_test_name("s2_4_blank_lines").as_deref(),
            Some("2.4")
        );
        assert_eq!(id_from_test_name("s7_fixpoint").as_deref(), Some("7"));
        assert_eq!(id_from_test_name("s10_12_x").as_deref(), Some("10.12"));
        assert_eq!(id_from_test_name("setup"), None);
        assert_eq!(id_from_test_name("s2_4"), None);
    }

    #[test]
    fn comments_count_only_in_test_context() {
        let src = "// SPEC §2.4 impl note\nfn lex() {}\n#[cfg(test)]\nmod t {\n\
                   // SPEC §2.1, §2.4\n#[test] fn s7_converges() {}\n}\n";
        let hits = scan_source(src, "f.rs", false);
        let ids: Vec<&str> = hits.iter().map(|h| h.id.as_str()).collect();
        assert_eq!(ids, ["2.1", "2.4", "7"]);
        assert_eq!(hits[0].location, "f.rs:5");
    }

    #[test]
    fn coverage_uses_leaves_and_reports_dangling() {
        let s = parse_spec(SPEC);
        let hits = vec![
            Hit {
                id: "2.4".into(),
                location: "a:1".into(),
            },
            Hit {
                id: "9.9".into(),
                location: "b:2".into(),
            },
        ];
        let c = compute(&s, &hits);
        let ids: Vec<&str> = c.rows.iter().map(|r| r.0.id.as_str()).collect();
        assert_eq!(ids, ["0", "2.1", "2.4", "7"]);
        assert_eq!(c.covered(), 1);
        assert_eq!(c.dangling.len(), 1);
    }
}
