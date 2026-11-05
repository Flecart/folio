//! `dist/selection.txt`: the rules that pick TeX Live files for each bundle tier
//! (ADR-0010).

use crate::util::Result;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// A bundle tier: one installable package.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Tier {
    /// `folio`: the binary and `/usr/share/folio/texmf`.
    Core,
    /// `folio-fonts-extra`: `/usr/share/folio/texmf-extra`.
    Extra,
}

impl Tier {
    pub const ALL: [Tier; 2] = [Tier::Core, Tier::Extra];

    pub fn name(self) -> &'static str {
        match self {
            Tier::Core => "core",
            Tier::Extra => "extra",
        }
    }

    pub fn parse(s: &str) -> Option<Tier> {
        match s {
            "core" => Some(Tier::Core),
            "extra" => Some(Tier::Extra),
            _ => None,
        }
    }

    /// The directory name of the tier's data tree under `share/folio`.
    pub fn tree_dir(self) -> &'static str {
        match self {
            Tier::Core => "texmf",
            Tier::Extra => "texmf-extra",
        }
    }

    /// The package name.
    pub fn package(self) -> &'static str {
        match self {
            Tier::Core => "folio",
            Tier::Extra => "folio-fonts-extra",
        }
    }
}

/// One rule of the selection.
#[derive(Debug)]
pub enum Rule {
    /// Files of the local TeX Live matching any of the expanded patterns.
    Files {
        tier: Option<Tier>,
        patterns: Vec<String>,
    },
    /// PK fonts generated with METAFONT: (font, dpi).
    Pk {
        tier: Tier,
        fonts: Vec<(String, u32)>,
    },
}

/// Parses `dist/selection.txt`.
pub fn parse(text: &str) -> Result<Vec<Rule>> {
    let mut rules = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut it = line.split_whitespace();
        let tier_s = it.next().unwrap_or("");
        let tier = if tier_s == "skip" {
            None
        } else {
            Some(
                Tier::parse(tier_s)
                    .ok_or_else(|| format!("selection.txt:{}: unknown tier `{tier_s}`", n + 1))?,
            )
        };
        let rest: Vec<&str> = it.collect();
        if rest.first() == Some(&"pk") {
            let tier = tier.ok_or_else(|| format!("selection.txt:{}: `skip pk`", n + 1))?;
            let mut fonts = Vec::new();
            for spec in &rest[1..] {
                let (font, dpis) = spec
                    .split_once('@')
                    .ok_or_else(|| format!("selection.txt:{}: `{spec}` is not font@dpi", n + 1))?;
                for d in dpis.split(',') {
                    let dpi = d
                        .parse::<u32>()
                        .map_err(|_| format!("selection.txt:{}: bad dpi `{d}`", n + 1))?;
                    fonts.push((font.to_string(), dpi));
                }
            }
            rules.push(Rule::Pk { tier, fonts });
        } else if rest.len() == 1 {
            rules.push(Rule::Files {
                tier,
                patterns: expand_braces(rest[0]),
            });
        } else {
            return Err(format!(
                "selection.txt:{}: expected `<tier> <pattern>`",
                n + 1
            ));
        }
    }
    Ok(rules)
}

/// Expands `{a,b}` alternations (not nested).
pub fn expand_braces(p: &str) -> Vec<String> {
    let Some(open) = p.find('{') else {
        return vec![p.to_string()];
    };
    let Some(close) = p[open..].find('}').map(|c| c + open) else {
        return vec![p.to_string()];
    };
    let (head, alts, tail) = (&p[..open], &p[open + 1..close], &p[close + 1..]);
    let mut out = Vec::new();
    for a in alts.split(',') {
        for t in expand_braces(tail) {
            out.push(format!("{head}{a}{t}"));
        }
    }
    out
}

/// `*` matches any run of characters (within one path component).
pub fn wild_match(pat: &str, s: &str) -> bool {
    let (p, s) = (pat.as_bytes(), s.as_bytes());
    let (mut pi, mut si) = (0usize, 0usize);
    let (mut star, mut mark) = (None, 0usize);
    while si < s.len() {
        if pi < p.len() && p[pi] != b'*' && p[pi] == s[si] {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star = Some(pi);
            mark = si;
            pi += 1;
        } else if let Some(st) = star {
            pi = st + 1;
            mark += 1;
            si = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

/// The files of `root` matching `pattern` (texmf-relative, `/`-separated).
fn glob(root: &Path, pattern: &str) -> Vec<String> {
    let mut cur: Vec<(PathBuf, String)> = vec![(root.to_path_buf(), String::new())];
    let comps: Vec<&str> = pattern.split('/').collect();
    for (i, c) in comps.iter().enumerate() {
        let last = i + 1 == comps.len();
        let mut next = Vec::new();
        for (dir, rel) in &cur {
            let join = |n: &str| {
                if rel.is_empty() {
                    n.to_string()
                } else {
                    format!("{rel}/{n}")
                }
            };
            if c.contains('*') {
                let Ok(rd) = std::fs::read_dir(dir) else {
                    continue;
                };
                let mut names: Vec<String> = rd
                    .flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| wild_match(c, n))
                    .collect();
                names.sort();
                for n in names {
                    next.push((dir.join(&n), join(&n)));
                }
            } else {
                next.push((dir.join(c), join(c)));
            }
        }
        cur = next
            .into_iter()
            .filter(|(p, _)| if last { p.is_file() } else { p.is_dir() })
            .collect();
    }
    cur.into_iter().map(|c| c.1).collect()
}

/// A selected file: its tier and where it is on this machine.
#[derive(Debug, Clone)]
pub struct Selected {
    pub tier: Tier,
    pub source: PathBuf,
}

/// Applies the file rules to the texmf `roots` (earlier roots win for a path):
/// texmf-relative path -> selection.
pub fn select(rules: &[Rule], roots: &[PathBuf]) -> BTreeMap<String, Selected> {
    let mut decided: BTreeMap<String, Option<Selected>> = BTreeMap::new();
    for r in rules {
        let Rule::Files { tier, patterns } = r else {
            continue;
        };
        for p in patterns {
            for root in roots {
                for found in glob(root, p) {
                    // Debian gzips documentation; the tree has TeX Live's name and content
                    let rel = match found.strip_suffix(".gz") {
                        Some(r) if found.starts_with("doc/") => r.to_string(),
                        _ => found.clone(),
                    };
                    decided.entry(rel).or_insert_with(|| {
                        tier.map(|t| Selected {
                            tier: t,
                            source: root.join(&found),
                        })
                    });
                }
            }
        }
    }
    decided
        .into_iter()
        .filter_map(|(k, v)| v.map(|v| (k, v)))
        .collect()
}

/// The generated PK fonts: (tier, font, dpi).
pub fn pk_fonts(rules: &[Rule]) -> Vec<(Tier, String, u32)> {
    let mut out = Vec::new();
    for r in rules {
        if let Rule::Pk { tier, fonts } = r {
            for (f, d) in fonts {
                out.push((*tier, f.clone(), *d));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn braces_and_wildcards() {
        assert_eq!(
            expand_braces("a/{x,y}{1,2}.tfm"),
            ["a/x1.tfm", "a/x2.tfm", "a/y1.tfm", "a/y2.tfm"]
        );
        assert!(wild_match("*.tfm", "cmr10.tfm"));
        assert!(wild_match("ec-*.tfm", "ec-lmr10.tfm"));
        assert!(!wild_match("ec-*.tfm", "ts1-lmr10.tfm"));
        assert!(wild_match("*", "x"));
        assert!(wild_match("u*.fd", "ucmr.fd"));
    }

    #[test]
    fn selection_parses() {
        let r = parse("# c\ncore fonts/{a,b}/*.tfm\nskip x\ncore pk bbm10@600,657\n")
            .expect("valid selection");
        assert_eq!(r.len(), 3);
        assert_eq!(
            pk_fonts(&r),
            vec![
                (Tier::Core, "bbm10".to_string(), 600),
                (Tier::Core, "bbm10".to_string(), 657)
            ]
        );
        assert!(parse("bogus x\n").is_err());
    }
}
