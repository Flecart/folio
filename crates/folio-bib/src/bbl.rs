//! A typed reader for the `.bbl` text that styles produce.
//!
//! [`Bibliography::parse`] splits a `thebibliography` environment into its
//! [`BibItem`]s so the document layer can render them without re-parsing TeX:
//!
//! ```text
//! \begin{thebibliography}{widest-label}
//! <setup: \providecommand, \newcommand, ... lines>
//! \bibitem[label]{key}
//! block \newblock block \newblock ...
//! \end{thebibliography}
//! ```
//!
//! natbib's author–year labels `\bibitem[Short(Year)Long]{key}` (also written with an
//! outer brace pair, `\bibitem[{Short(Year)Long}]{key}`) are split into
//! [`NatbibLabel`]s. Only the bracket/brace structure is interpreted; block texts are
//! returned verbatim (TeX source) for the normal parser.

/// A parsed `.bbl`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bibliography {
    /// Text before `\begin{thebibliography}` (for example `@preamble` contents).
    pub before: String,
    /// The argument of `\begin{thebibliography}`: the widest label, used for the
    /// label width.
    pub widest_label: String,
    /// Text between the `\begin` line and the first `\bibitem` (setup commands).
    pub setup: String,
    /// The items, in order.
    pub items: Vec<BibItem>,
    /// Text after `\end{thebibliography}`.
    pub after: String,
    /// Whether `\begin{thebibliography}` was found at all.
    pub found: bool,
}

/// One `\bibitem`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BibItem {
    /// The cite key.
    pub key: String,
    /// The optional label `[..]` as written (without the brackets), if any.
    pub label: Option<String>,
    /// The label split into natbib's parts, if it has the `Short(Year)Long` form.
    pub natbib: Option<NatbibLabel>,
    /// The entry text after `\bibitem[..]{..}` up to the next item, trimmed.
    pub body: String,
    /// `body` split at `\newblock`, each block trimmed (empty blocks dropped).
    pub blocks: Vec<String>,
}

/// natbib's label parts: `\bibitem[Short(Year)Long]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NatbibLabel {
    /// The short author list (for `\citet`).
    pub short: String,
    /// The year (may carry a suffix such as `1999a`, often as `{\natexlab{a}}`).
    pub year: String,
    /// The full author list, if given (natbib uses `short` otherwise).
    pub long: Option<String>,
}

impl NatbibLabel {
    /// Splits a label; `None` if it has no `(..)` at brace level 0.
    pub fn parse(label: &str) -> Option<NatbibLabel> {
        let l = strip_outer_braces(label.trim());
        let b = l.as_bytes();
        let mut depth = 0i32;
        let mut open = None;
        for (i, &c) in b.iter().enumerate() {
            match c {
                b'{' => depth += 1,
                b'}' => depth -= 1,
                b'(' if depth == 0 => {
                    open = Some(i);
                    break;
                }
                _ => {}
            }
        }
        let open = open?;
        let mut depth = 0i32;
        let mut close = None;
        for (i, &c) in b.iter().enumerate().skip(open + 1) {
            match c {
                b'{' => depth += 1,
                b'}' => depth -= 1,
                b')' if depth == 0 => {
                    close = Some(i);
                    break;
                }
                _ => {}
            }
        }
        let close = close?;
        let long = l[close + 1..].trim();
        Some(NatbibLabel {
            short: l[..open].trim().to_owned(),
            year: l[open + 1..close].to_owned(),
            long: (!long.is_empty()).then(|| long.to_owned()),
        })
    }
}

/// Removes one brace pair enclosing all of `s`.
fn strip_outer_braces(s: &str) -> &str {
    let b = s.as_bytes();
    if b.first() != Some(&b'{') || b.last() != Some(&b'}') {
        return s;
    }
    let mut depth = 0i32;
    for (i, &c) in b.iter().enumerate() {
        match c {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 && i + 1 != b.len() {
                    return s;
                }
            }
            _ => {}
        }
    }
    &s[1..s.len() - 1]
}

/// Reads a balanced group starting at `s[i]` (which is `open`); returns the content and
/// the index after the closing delimiter. Braces nest inside brackets.
fn group(s: &str, i: usize, open: u8, close: u8) -> Option<(&str, usize)> {
    let b = s.as_bytes();
    if b.get(i) != Some(&open) {
        return None;
    }
    let mut depth = 0i32;
    let mut brace = 0i32;
    let mut j = i;
    while j < b.len() {
        let c = b[j];
        if c == b'\\' {
            j += 2;
            continue;
        }
        if open == b'[' {
            match c {
                b'{' => brace += 1,
                b'}' => brace -= 1,
                b'[' if brace == 0 => depth += 1,
                b']' if brace == 0 => {
                    depth -= 1;
                    if depth == 0 {
                        return Some((&s[i + 1..j], j + 1));
                    }
                }
                _ => {}
            }
        } else if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                return Some((&s[i + 1..j], j + 1));
            }
        }
        j += 1;
    }
    None
}

fn skip_ws(s: &str, mut i: usize) -> usize {
    let b = s.as_bytes();
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

/// Finds the next `\name` that is a whole control word (not a prefix of a longer one).
fn find_cs(s: &str, from: usize, name: &str) -> Option<usize> {
    let mut i = from;
    while let Some(k) = s[i..].find(name) {
        let at = i + k;
        let after = s.as_bytes().get(at + name.len()).copied();
        if !after.is_some_and(|c| c.is_ascii_alphabetic()) {
            return Some(at);
        }
        i = at + name.len();
    }
    None
}

impl Bibliography {
    /// Parses `.bbl` text. Never panics; text it cannot interpret stays in
    /// [`Bibliography::before`] / [`BibItem::body`].
    pub fn parse(text: &str) -> Bibliography {
        let mut bib = Bibliography::default();
        let Some(begin) = text.find("\\begin{thebibliography}") else {
            text.clone_into(&mut bib.before);
            return bib;
        };
        bib.found = true;
        text[..begin].clone_into(&mut bib.before);
        let mut i = begin + "\\begin{thebibliography}".len();
        i = skip_ws(text, i);
        if let Some((w, j)) = group(text, i, b'{', b'}') {
            w.clone_into(&mut bib.widest_label);
            i = j;
        }
        let end = find_cs(text, i, "\\end{thebibliography}").unwrap_or(text.len());
        text.get(end + "\\end{thebibliography}".len()..)
            .unwrap_or("")
            .clone_into(&mut bib.after);
        let body = &text[..end];
        let mut starts = Vec::new();
        let mut k = i;
        while let Some(p) = find_cs(body, k, "\\bibitem") {
            starts.push(p);
            k = p + "\\bibitem".len();
        }
        body[i..starts.first().copied().unwrap_or(end)]
            .trim()
            .clone_into(&mut bib.setup);
        for (n, &st) in starts.iter().enumerate() {
            let stop = starts.get(n + 1).copied().unwrap_or(end);
            let item = &body[st..stop];
            let mut j = skip_ws(item, "\\bibitem".len());
            let mut label = None;
            if let Some((l, nj)) = group(item, j, b'[', b']') {
                label = Some(l.to_owned());
                j = skip_ws(item, nj);
            }
            let (key, j) = match group(item, j, b'{', b'}') {
                Some((k, nj)) => (k.trim().to_owned(), nj),
                None => (String::new(), j),
            };
            let rest = item[j..].trim();
            let mut blocks = Vec::new();
            let mut from = 0usize;
            loop {
                let next = find_cs(rest, from, "\\newblock");
                let piece = rest[from..next.unwrap_or(rest.len())].trim();
                if !piece.is_empty() {
                    blocks.push(piece.to_owned());
                }
                match next {
                    Some(p) => from = p + "\\newblock".len(),
                    None => break,
                }
            }
            let natbib = label.as_deref().and_then(NatbibLabel::parse);
            bib.items.push(BibItem {
                key,
                label,
                natbib,
                body: rest.to_owned(),
                blocks,
            });
        }
        bib
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    // SPEC §7.1: the .bbl structure handed to the document layer
    #[test]
    fn s7_1_parses_plain_and_natbib_bbl() {
        let t = "\\begin{thebibliography}{10}\n\\providecommand{\\natexlab}[1]{#1}\n\n\\bibitem[{CTAN Team}(2023)]{ctan}\n{CTAN Team}.\n\\newblock The archive.\n\n\\bibitem[{Knuth(1984)}]{knuth}\nD.~Knuth.\n\\newblock Literate.\n\n\\bibitem{x}\nPlain.\n\n\\end{thebibliography}\n";
        let b = Bibliography::parse(t);
        assert!(b.found);
        assert_eq!(b.widest_label, "10");
        assert_eq!(b.setup, "\\providecommand{\\natexlab}[1]{#1}");
        assert_eq!(b.items.len(), 3);
        let n = b.items[0].natbib.as_ref().unwrap();
        assert_eq!(n.short, "{CTAN Team}");
        assert_eq!(n.year, "2023");
        assert_eq!(n.long, None);
        assert_eq!(b.items[0].blocks, vec!["{CTAN Team}.", "The archive."]);
        let n = b.items[1].natbib.as_ref().unwrap();
        assert_eq!((n.short.as_str(), n.year.as_str()), ("Knuth", "1984"));
        assert_eq!(b.items[2].label, None);
        assert_eq!(b.items[2].key, "x");
    }

    #[test]
    fn s7_1_natbib_long_names() {
        let n = NatbibLabel::parse("Jones et~al.(1990{\\natexlab{a}})Jones, Baker, and Williams")
            .unwrap();
        assert_eq!(n.short, "Jones et~al.");
        assert_eq!(n.year, "1990{\\natexlab{a}}");
        assert_eq!(n.long.as_deref(), Some("Jones, Baker, and Williams"));
    }
}
