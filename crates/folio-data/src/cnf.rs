//! `texmf.cnf`-style configuration: variables, `$VAR` expansion, brace expansion and
//! path elements (SPEC §8.1). Written from the kpathsea manual's description of the
//! file format ("Config files", "Path expansion").

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Configuration variables: `name` or `name.progname` → value. The first definition
/// of a key wins.
#[derive(Clone, Debug, Default)]
pub(crate) struct Cnf {
    vars: HashMap<String, String>,
    /// The program name used for `VAR.progname` and `VAR_progname`.
    pub progname: String,
    /// Variables set by the program (`MAKETEX_MODE`, `SELFAUTOLOC`, ...): used when
    /// neither the environment nor the configuration has them.
    pub builtins: HashMap<String, String>,
    /// Read the process environment (off only in tests).
    pub use_env: bool,
}

impl Cnf {
    pub fn new(progname: &str) -> Cnf {
        Cnf {
            vars: HashMap::new(),
            progname: progname.to_string(),
            builtins: HashMap::new(),
            use_env: true,
        }
    }

    /// Adds the definitions of one `texmf.cnf`-style text (earlier ones win).
    pub fn add_text(&mut self, text: &str) {
        let mut logical = String::new();
        for raw in text.lines() {
            let line = raw.trim_end();
            if let Some(cont) = line.strip_suffix('\\') {
                logical.push_str(cont);
                continue;
            }
            logical.push_str(line);
            let l = std::mem::take(&mut logical);
            self.add_line(&l);
        }
        if !logical.is_empty() {
            self.add_line(&logical);
        }
    }

    /// Adds one definition `VAR[.prog] [=] value`; comment and blank lines are ignored.
    pub fn add_line(&mut self, line: &str) {
        let l = line.trim();
        if l.is_empty() || l.starts_with('%') || l.starts_with('#') {
            return;
        }
        let end = l
            .find(|c: char| c.is_whitespace() || c == '=')
            .unwrap_or(l.len());
        let key = &l[..end];
        let rest = l[end..].trim_start();
        let rest = rest.strip_prefix('=').unwrap_or(rest).trim();
        if key.is_empty() {
            return;
        }
        self.vars
            .entry(key.to_string())
            .or_insert_with(|| rest.to_string());
    }

    fn env(&self, name: &str) -> Option<String> {
        if !self.use_env {
            return None;
        }
        let q = format!("{name}_{}", self.progname);
        std::env::var(&q).ok().or_else(|| std::env::var(name).ok())
    }

    /// The configuration value of `name` (`name.progname` first), unexpanded.
    pub fn cnf_value(&self, name: &str) -> Option<&str> {
        self.vars
            .get(&format!("{name}.{}", self.progname))
            .or_else(|| self.vars.get(name))
            .map(String::as_str)
    }

    /// The raw value of `name`: environment, configuration, then builtin. An
    /// environment value has its empty elements replaced by the configuration value
    /// (kpathsea's extra colon).
    pub fn raw(&self, name: &str) -> Option<String> {
        if let Some(e) = self.env(name) {
            let dflt = self
                .cnf_value(name)
                .map(str::to_string)
                .or_else(|| self.builtins.get(name).cloned());
            return Some(match dflt {
                Some(d) => fill_extra_colons(&e, &d),
                None => e,
            });
        }
        self.cnf_value(name)
            .map(str::to_string)
            .or_else(|| self.builtins.get(name).cloned())
    }

    /// The value of `name` with variables expanded (no brace expansion).
    pub fn value(&self, name: &str) -> Option<String> {
        self.raw(name).map(|v| self.expand(&v, 0))
    }

    /// Expands `$VAR` and `${VAR}` in `s`.
    pub fn expand(&self, s: &str, depth: u32) -> String {
        if depth > 20 || !s.contains('$') {
            return s.to_string();
        }
        let mut out = String::with_capacity(s.len());
        let b = s.as_bytes();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'$' {
                let (name, next) = if b.get(i + 1) == Some(&b'{') {
                    match s[i + 2..].find('}') {
                        Some(e) => (&s[i + 2..i + 2 + e], i + 3 + e),
                        None => ("", i + 1),
                    }
                } else {
                    let e = s[i + 1..]
                        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                        .map_or(s.len(), |e| i + 1 + e);
                    (&s[i + 1..e], e)
                };
                if name.is_empty() {
                    out.push('$');
                    i += 1;
                    continue;
                }
                if let Some(v) = self.raw(name) {
                    out.push_str(&self.expand(&v, depth + 1));
                }
                i = next;
            } else {
                let start = i;
                while i < b.len() && b[i] != b'$' {
                    i += 1;
                }
                out.push_str(&s[start..i]);
            }
        }
        out
    }
}

/// Replaces empty elements of an environment path (leading, trailing or doubled `:`)
/// by `dflt`; only the first empty element is filled, as kpathsea does.
fn fill_extra_colons(env: &str, dflt: &str) -> String {
    let sep = if env.contains(';') && !env.contains(':') {
        ';'
    } else {
        ':'
    };
    let parts: Vec<&str> = env.split(sep).collect();
    if parts.len() < 2 || !parts.iter().any(|p| p.is_empty()) {
        return env.to_string();
    }
    let mut out = Vec::with_capacity(parts.len());
    let mut done = false;
    for p in parts {
        if p.is_empty() && !done {
            out.push(dflt);
            done = true;
        } else if !p.is_empty() {
            out.push(p);
        }
    }
    out.join(":")
}

/// Brace expansion: `a{b,c}d` → `abd`, `acd` (nested braces allowed).
pub(crate) fn brace_expand(s: &str) -> Vec<String> {
    let b = s.as_bytes();
    let Some(open) = b.iter().position(|&c| c == b'{') else {
        return vec![s.to_string()];
    };
    let mut depth = 0;
    let mut close = None;
    let mut commas = Vec::new();
    for (k, &c) in b.iter().enumerate().skip(open) {
        match c {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(k);
                    break;
                }
            }
            b',' if depth == 1 => commas.push(k),
            _ => {}
        }
    }
    let Some(close) = close else {
        return vec![s.to_string()];
    };
    let (pre, post) = (&s[..open], &s[close + 1..]);
    let mut bounds = vec![open];
    bounds.extend(&commas);
    bounds.push(close);
    let mut out = Vec::new();
    for w in bounds.windows(2) {
        let alt = &s[w[0] + 1..w[1]];
        for e in brace_expand(&format!("{pre}{alt}{post}")) {
            out.push(e);
        }
    }
    out
}

/// One element of a search path.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Element {
    /// The directory (absolute, or relative to the current directory).
    pub dir: PathBuf,
    /// `dir//`: the directory and all its subdirectories.
    pub subdirs: bool,
    /// `!!dir`: only through an `ls-R` database.
    pub db_only: bool,
}

/// Splits an expanded path into elements (`:` or `;` separated, braces expanded, `~`
/// replaced by `home`).
pub(crate) fn parse_path(path: &str, home: Option<&Path>) -> Vec<Element> {
    let mut out: Vec<Element> = Vec::new();
    // keep: the elements so far (a path can expand to hundreds: no quadratic search)
    let mut seen = std::collections::HashSet::new();
    for top in split_top(path) {
        for e in brace_expand(&top) {
            for part in e.split([':', ';']) {
                if part.is_empty() {
                    continue;
                }
                let (db_only, rest) = match part.strip_prefix("!!") {
                    Some(r) => (true, r),
                    None => (false, part),
                };
                let (subdirs, rest) = if rest.ends_with("//") {
                    (true, rest.trim_end_matches('/'))
                } else {
                    (
                        false,
                        rest.strip_suffix('/')
                            .filter(|r| !r.is_empty())
                            .unwrap_or(rest),
                    )
                };
                let rest = if rest.is_empty() { "/" } else { rest };
                let dir = match (rest.strip_prefix('~'), home) {
                    (Some(r), Some(h)) if r.is_empty() || r.starts_with('/') => {
                        h.join(r.trim_start_matches('/'))
                    }
                    _ => PathBuf::from(rest),
                };
                let el = Element {
                    dir,
                    subdirs,
                    db_only,
                };
                if seen.insert(el.clone()) {
                    out.push(el);
                }
            }
        }
    }
    out
}

/// Splits on `:`/`;` outside braces.
fn split_top(path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut cur = String::new();
    for c in path.chars() {
        match c {
            '{' => {
                depth += 1;
                cur.push(c);
            }
            '}' => {
                depth -= 1;
                cur.push(c);
            }
            ':' | ';' if depth <= 0 => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cnf(text: &str) -> Cnf {
        let mut c = Cnf::new("pdflatex");
        c.use_env = false;
        c.add_text(text);
        c
    }

    // SPEC §8.1: texmf.cnf syntax.
    #[test]
    fn s8_1_cnf_lines_and_precedence() {
        let c =
            cnf("% comment\nA = 1\nA = 2\nB.pdflatex = x\nB = y\nC \\\n  = cont\\\ninued\nD 4\n");
        assert_eq!(c.value("A").as_deref(), Some("1"));
        assert_eq!(c.value("B").as_deref(), Some("x"));
        assert_eq!(c.value("C").as_deref(), Some("continued"));
        assert_eq!(c.value("D").as_deref(), Some("4"));
    }

    // SPEC §8.1: variable and brace expansion.
    #[test]
    fn s8_1_expansion() {
        let c = cnf("R = /r\nT = {$R,!!/s}\nP = .:$T/fonts/tfm//:${R}/x\n");
        assert_eq!(
            c.value("P").as_deref(),
            Some(".:{/r,!!/s}/fonts/tfm//:/r/x")
        );
        let els = parse_path(&c.value("P").unwrap_or_default(), None);
        let show: Vec<_> = els
            .iter()
            .map(|e| (e.dir.display().to_string(), e.subdirs, e.db_only))
            .collect();
        assert_eq!(
            show,
            [
                (".".into(), false, false),
                ("/r/fonts/tfm".into(), true, false),
                ("/s/fonts/tfm".into(), true, true),
                ("/r/x".into(), false, false)
            ]
        );
        assert_eq!(brace_expand("{{}/a,b}c"), ["/ac", "bc"]);
        assert_eq!(
            brace_expand("x/{latex,generic,}//"),
            ["x/latex//", "x/generic//", "x///"]
        );
    }

    // SPEC §8.1: extra colons in environment paths.
    #[test]
    fn s8_1_extra_colon() {
        assert_eq!(fill_extra_colons(".:mine:", "dflt"), ".:mine:dflt");
        assert_eq!(fill_extra_colons(":mine", "dflt"), "dflt:mine");
        assert_eq!(fill_extra_colons("a::b", "d"), "a:d:b");
        assert_eq!(fill_extra_colons("only", "d"), "only");
    }
}
