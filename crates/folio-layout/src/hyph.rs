//! Liang hyphenation patterns (SPEC §6.2; TeX: The Program §919–§965).
//!
//! Patterns and exceptions are read from the standard TeX pattern files
//! (`hyphen.tex`, `hyph-*.tex`): the contents of `\patterns{...}` and
//! `\hyphenation{...}` are parsed directly, without running TeX. Letters are
//! Unicode scalar values; the line breaker maps font characters to them
//! through its lowercase table, so the patterns are independent of the font
//! encoding.

use crate::font::{FileKind, FileResolver, LoadError};
use std::collections::HashMap;

/// A trie node: sorted children and an optional output (pattern values).
#[derive(Clone, Debug, Default)]
struct TrieNode {
    children: Vec<(u32, u32)>,
    output: Option<u32>,
}

/// Hyphenation patterns and exceptions for one language.
#[derive(Clone, Debug)]
pub struct Patterns {
    nodes: Vec<TrieNode>,
    outputs: Vec<Vec<u8>>,
    exceptions: HashMap<Vec<u32>, Vec<usize>>,
    count: usize,
    /// [`Patterns::hyphenate`]'s pattern values by word, before the `left_min` and
    /// `right_min` limits: a document's words recur. Cleared when patterns or
    /// exceptions are added.
    memo: Memo,
}

/// [`Patterns::hyphenate`]'s cache; a clone starts empty.
#[derive(Debug, Default)]
struct Memo(std::sync::Mutex<HashMap<Vec<u32>, Vec<u8>>>);

impl Clone for Memo {
    fn clone(&self) -> Self {
        Memo::default()
    }
}

/// The boundary symbol (`.` in pattern files), TeX's `hc[0] = 0`.
const BOUNDARY: u32 = 0;

/// A problem in a pattern file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PatternError {
    /// A `\patterns` or `\hyphenation` group is not closed.
    Unclosed(&'static str),
    /// A pattern has two digits in a row or other junk.
    BadPattern(String),
    /// Two patterns have the same letters but different values.
    Duplicate(String),
}

impl std::fmt::Display for PatternError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PatternError::Unclosed(what) => write!(f, "unclosed \\{what}{{...}} group"),
            PatternError::BadPattern(p) => write!(f, "bad hyphenation pattern `{p}`"),
            PatternError::Duplicate(p) => write!(f, "duplicate pattern `{p}`"),
        }
    }
}

impl std::error::Error for PatternError {}

impl Default for Patterns {
    fn default() -> Self {
        Patterns {
            nodes: vec![TrieNode::default()],
            outputs: Vec::new(),
            exceptions: HashMap::new(),
            count: 0,
            memo: Memo::default(),
        }
    }
}

impl Patterns {
    /// No patterns at all (`nohyphenation`).
    pub fn empty() -> Patterns {
        Patterns::default()
    }

    /// Number of patterns.
    pub fn len(&self) -> usize {
        self.count
    }

    /// Are there no patterns?
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Number of exception words.
    pub fn exception_count(&self) -> usize {
        self.exceptions.len()
    }

    /// Loads a pattern file through `resolver` (e.g. `hyphen.tex`). The compiled
    /// patterns of a file are kept in the derived-data cache (SPEC §8.1), as pdfTeX
    /// keeps them in its format.
    pub fn load(resolver: &dyn FileResolver, file: &str) -> Result<Patterns, LoadError> {
        const KIND: &str = "hyph1";
        let path = resolver
            .find(file, FileKind::Tex)
            .ok_or_else(|| LoadError::NotFound(file.to_string()))?;
        if let Some(p) = folio_data::derived::load(KIND, &path).and_then(|b| Patterns::decode(&b)) {
            return Ok(p);
        }
        let data = resolver
            .read(&path)
            .map_err(|e| LoadError::Io(file.to_string(), e))?;
        let text = String::from_utf8_lossy(&data);
        let p = Patterns::from_tex(&text)
            .map_err(|e| LoadError::Io(file.to_string(), std::io::Error::other(e.to_string())))?;
        folio_data::derived::store(KIND, &path, &p.encode());
        Ok(p)
    }

    /// The patterns as derived-data cache bytes.
    fn encode(&self) -> Vec<u8> {
        let mut w = folio_data::derived::Writer::default();
        w.u64(self.count as u64);
        w.u64(self.nodes.len() as u64);
        for n in &self.nodes {
            w.u32(n.output.unwrap_or(u32::MAX));
            w.u32(n.children.len() as u32);
            for &(sym, to) in &n.children {
                w.u32(sym);
                w.u32(to);
            }
        }
        w.u64(self.outputs.len() as u64);
        for o in &self.outputs {
            w.blob(o);
        }
        w.u64(self.exceptions.len() as u64);
        for (word, hyphens) in &self.exceptions {
            w.u32s(word);
            let h: Vec<u64> = hyphens.iter().map(|&h| h as u64).collect();
            w.u64s(&h);
        }
        w.0
    }

    /// [`Patterns::encode`]'s bytes back; `None` if they are not consistent patterns.
    fn decode(b: &[u8]) -> Option<Patterns> {
        let mut r = folio_data::derived::Reader::new(b);
        let small = |v: u64| usize::try_from(v).ok().filter(|&n| n <= b.len());
        let count = small(r.u64()?)?;
        let n_nodes = small(r.u64()?)?;
        let mut nodes = Vec::with_capacity(n_nodes);
        for _ in 0..n_nodes {
            let out = r.u32()?;
            let k = small(u64::from(r.u32()?))?;
            let mut children = Vec::with_capacity(k);
            for _ in 0..k {
                children.push((r.u32()?, r.u32()?));
            }
            nodes.push(TrieNode {
                children,
                output: (out != u32::MAX).then_some(out),
            });
        }
        let n_out = small(r.u64()?)?;
        let mut outputs = Vec::with_capacity(n_out);
        for _ in 0..n_out {
            outputs.push(r.blob()?.to_vec());
        }
        let n_exc = small(r.u64()?)?;
        let mut exceptions = HashMap::with_capacity(n_exc);
        for _ in 0..n_exc {
            let word = r.u32s()?;
            let h = r.u64s()?;
            let h = h
                .into_iter()
                .map(usize::try_from)
                .collect::<Result<_, _>>()
                .ok()?;
            exceptions.insert(word, h);
        }
        // every child and output index in range
        let ok = r.is_empty()
            && !nodes.is_empty()
            && nodes.iter().all(|n| {
                n.children
                    .iter()
                    .all(|&(_, to)| (to as usize) < nodes.len())
                    && n.output.is_none_or(|o| (o as usize) < outputs.len())
            });
        ok.then(|| Patterns {
            nodes,
            outputs,
            exceptions,
            count,
            memo: Memo::default(),
        })
    }

    /// Parses the `\patterns{}` and `\hyphenation{}` groups of a TeX file.
    pub fn from_tex(source: &str) -> Result<Patterns, PatternError> {
        let mut p = Patterns::default();
        let text: String = source
            .lines()
            .map(|l| match l.find('%') {
                Some(i) => &l[..i],
                None => l,
            })
            .collect::<Vec<_>>()
            .join("\n");
        for (cmd, body) in groups(&text)? {
            for word in body.split_whitespace() {
                if cmd == "patterns" {
                    p.add_pattern(word)?;
                } else {
                    p.add_exception(word);
                }
            }
        }
        Ok(p)
    }

    /// Adds one pattern such as `.ach4` or `4b1c`.
    pub fn add_pattern(&mut self, pat: &str) -> Result<(), PatternError> {
        self.memo = Memo::default();
        let mut letters: Vec<u32> = Vec::new();
        let mut values: Vec<u8> = vec![0];
        for ch in pat.chars() {
            if let Some(d) = ch.to_digit(10) {
                let last = values
                    .last_mut()
                    .ok_or_else(|| PatternError::BadPattern(pat.to_string()))?;
                if *last != 0 {
                    return Err(PatternError::BadPattern(pat.to_string()));
                }
                *last = d as u8;
            } else {
                let sym = if ch == '.' {
                    BOUNDARY
                } else {
                    u32::from(lowercase(ch))
                };
                letters.push(sym);
                values.push(0);
            }
        }
        if letters.is_empty() {
            return Err(PatternError::BadPattern(pat.to_string()));
        }
        let mut node = 0usize;
        for &sym in &letters {
            node = match self.nodes[node]
                .children
                .binary_search_by_key(&sym, |&(s, _)| s)
            {
                Ok(i) => self.nodes[node].children[i].1 as usize,
                Err(i) => {
                    let new = self.nodes.len();
                    self.nodes.push(TrieNode::default());
                    self.nodes[node].children.insert(i, (sym, new as u32));
                    new
                }
            };
        }
        // trailing zeros are irrelevant
        while values.len() > 1 && values.last() == Some(&0) {
            values.pop();
        }
        match self.nodes[node].output {
            Some(o) if self.outputs[o as usize] != values => {
                Err(PatternError::Duplicate(pat.to_string()))
            }
            Some(_) => Ok(()),
            None => {
                self.nodes[node].output = Some(self.outputs.len() as u32);
                self.outputs.push(values);
                self.count += 1;
                Ok(())
            }
        }
    }

    /// Adds an exception such as `ta-ble` (TeX's `\hyphenation`).
    pub fn add_exception(&mut self, word: &str) {
        self.memo = Memo::default();
        let mut letters = Vec::new();
        let mut hyphens = Vec::new();
        for ch in word.chars() {
            if ch == '-' {
                hyphens.push(letters.len());
            } else {
                letters.push(u32::from(lowercase(ch)));
            }
        }
        self.exceptions.insert(letters, hyphens);
    }

    /// Computes TeX's `hyf` array for a lowercase word `hc[1..=n]`:
    /// `result[j]` is odd if a hyphen is allowed after letter `j`.
    /// `result` has `n + 1` entries; the `left_min`/`right_min` limits
    /// are applied (TeX §902).
    pub fn hyphenate(&self, word: &[u32], left_min: usize, right_min: usize) -> Vec<u8> {
        let n = word.len();
        let mut memo = self.memo.0.lock().ok();
        let mut hyf = if let Some(h) = memo.as_mut().and_then(|m| m.get(word)) {
            h.clone()
        } else {
            let h = self.values(word);
            if let Some(m) = memo.as_mut() {
                m.insert(word.to_vec(), h.clone());
            }
            h
        };
        drop(memo);
        for h in hyf.iter_mut().take(left_min.min(n + 1)) {
            *h = 0;
        }
        for j in 0..right_min.min(n + 1) {
            hyf[n - j] = 0;
        }
        hyf
    }

    /// The pattern (or exception) values of `word` (TeX §923).
    fn values(&self, word: &[u32]) -> Vec<u8> {
        let n = word.len();
        let mut hyf = vec![0u8; n + 1];
        if let Some(hs) = self.exceptions.get(word) {
            for &h in hs {
                if h <= n {
                    hyf[h] = 1;
                }
            }
        } else {
            // hc[0] = boundary, hc[1..=n] = word, hc[n+1] = boundary
            let mut hc = Vec::with_capacity(n + 2);
            hc.push(BOUNDARY);
            hc.extend_from_slice(word);
            hc.push(BOUNDARY);
            for start in 0..hc.len() {
                let mut node = 0usize;
                for (i, &sym) in hc[start..].iter().enumerate() {
                    let ch = &self.nodes[node].children;
                    match ch.binary_search_by_key(&sym, |&(s, _)| s) {
                        Ok(k) => node = ch[k].1 as usize,
                        Err(_) => break,
                    }
                    if let Some(o) = self.nodes[node].output {
                        // value v[k] sits before letter k of the pattern,
                        // i.e. after hc[start + k - 1]
                        for (k, &v) in self.outputs[o as usize].iter().enumerate() {
                            let pos = start + k;
                            if pos >= 1 && pos - 1 <= n && v > hyf[pos - 1] {
                                hyf[pos - 1] = v;
                            }
                        }
                    }
                    let _ = i;
                }
            }
        }
        hyf
    }

    /// Convenience: the word with `-` at every allowed hyphen
    /// (like `\showhyphens`).
    pub fn show(&self, word: &str, left_min: usize, right_min: usize) -> String {
        let w: Vec<u32> = word.chars().map(|c| u32::from(lowercase(c))).collect();
        let hyf = self.hyphenate(&w, left_min, right_min);
        let mut s = String::new();
        for (i, c) in word.chars().enumerate() {
            s.push(c);
            if hyf[i + 1] % 2 == 1 {
                s.push('-');
            }
        }
        s
    }
}

fn lowercase(c: char) -> char {
    let mut l = c.to_lowercase();
    match (l.next(), l.next()) {
        (Some(x), None) => x,
        _ => c,
    }
}

/// Finds `\patterns{...}` and `\hyphenation{...}` groups.
fn groups(text: &str) -> Result<Vec<(&'static str, &str)>, PatternError> {
    let mut out = Vec::new();
    let mut rest = text;
    loop {
        let next = ["patterns", "hyphenation"]
            .iter()
            .filter_map(|&cmd| rest.find(&format!("\\{cmd}")).map(|i| (i, cmd)))
            .min_by_key(|&(i, _)| i);
        let Some((i, cmd)) = next else { break };
        let after = &rest[i + cmd.len() + 1..];
        let Some(open) = after.find('{') else {
            return Err(PatternError::Unclosed(cmd));
        };
        if !after[..open].trim().is_empty() {
            rest = after;
            continue;
        }
        let body = &after[open + 1..];
        let Some(close) = body.find('}') else {
            return Err(PatternError::Unclosed(cmd));
        };
        out.push((cmd, &body[..close]));
        rest = &body[close + 1..];
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC §6.2: Liang hyphenation with TeX pattern semantics.
    #[test]
    fn s6_2_liang_example_from_texbook() {
        // Patterns from TeX: The Program §920 / Liang's thesis.
        let p = Patterns::from_tex(r"\patterns{.hy3p he2n hena4 hen5at 1na n2at 1tio 2io o2n}")
            .expect("patterns");
        assert_eq!(p.show("hyphenation", 2, 3), "hy-phen-ation");
    }

    #[test]
    fn s6_2_exceptions_override_patterns() {
        let p = Patterns::from_tex("\\patterns{1b}\n\\hyphenation{ta-ble}").expect("patterns");
        assert_eq!(p.show("table", 1, 1), "ta-ble");
        assert_eq!(p.show("abba", 1, 1), "a-b-ba");
    }

    #[test]
    fn s6_2_hyphen_minima_are_respected() {
        let p = Patterns::from_tex(r"\patterns{1a 1b 1c 1d 1e}").expect("patterns");
        assert_eq!(p.show("xabcde", 2, 3), "xa-b-cde");
        assert_eq!(p.show("xabcde", 3, 3), "xab-cde");
    }

    #[test]
    fn s6_2_duplicate_patterns_are_rejected() {
        assert!(Patterns::from_tex(r"\patterns{a1b a2b}").is_err());
        assert!(Patterns::from_tex(r"\patterns{a12b}").is_err());
    }
}
