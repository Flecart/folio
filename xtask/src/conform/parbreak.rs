//! Paragraph line-break agreement (SPEC §9.2): of the paragraphs whose words folio and
//! the reference both set, the share whose lines break at the same words. A pure function
//! over two `pdftotext -bbox-layout` outputs, used by `corpus run`/`report` (per document
//! and per set) and `corpus compare`.
//!
//! A *paragraph* is a pdftotext block of the reference, split at lines indented by 4–40bp
//! (a paragraph start inside a block), with at least two lines in either output. Words are
//! compared by an alphanumeric key (lower case, ligatures expanded); a line-end hyphen
//! joins the two pieces, and the break is then inside the word. Visual lines are rebuilt
//! from the words (a new line when the baseline moves by more than 6bp or the text goes
//! back left), since pdftotext splits one line at wide gaps. The words are aligned on
//! unique 5-word anchors (their longest increasing chain) with an LCS between anchors.
//! A paragraph is *matched* when all its words align in order, contiguously; it *agrees*
//! when the line-break positions inside it are equal. `FOLIO_PARBREAK_SHOW=1` prints
//! every matched paragraph that disagrees (both outputs' lines, `|` between them, and
//! their pages) to stderr, e.g. under `corpus compare`.
//!
//! Ported from the line-breaking round's `linestat.py`. Does not own: the other corpus
//! metrics (`metrics.rs`), the first divergence (`diverge.rs`).

/// The paragraph counts of one comparison.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ParBreaks {
    /// Reference paragraphs (two lines or more in either output).
    pub paragraphs: usize,
    /// Of those, the ones whose words all align.
    pub matched: usize,
    /// Of those, the ones whose line breaks are equal.
    pub agree: usize,
}

impl ParBreaks {
    /// `agree / matched`, in percent (0 when nothing matched).
    pub fn percent(&self) -> f64 {
        if self.matched == 0 {
            0.0
        } else {
            100.0 * self.agree as f64 / self.matched as f64
        }
    }
}

struct Tok {
    raw: String,
    block: usize,
    line: usize,
    page: usize,
    x0: f64,
    x1: f64,
    y1: f64,
}

struct Word {
    key: String,
    page: usize,
    block: usize,
    line: usize,
    /// Offsets in `key` where a line starts (0: the word starts a line).
    breaks: Vec<usize>,
}

fn key(w: &str) -> String {
    let mut s = String::new();
    for c in w.chars() {
        match c {
            'ﬀ' => s.push_str("ff"),
            'ﬁ' => s.push_str("fi"),
            'ﬂ' => s.push_str("fl"),
            'ﬃ' => s.push_str("ffi"),
            'ﬄ' => s.push_str("ffl"),
            c if c.is_alphanumeric() => s.extend(c.to_lowercase()),
            _ => {}
        }
    }
    s
}

fn attr(tag: &str, name: &str) -> f64 {
    let k = format!("{name}=\"");
    tag.find(&k)
        .and_then(|s| {
            let s = s + k.len();
            let e = tag[s..].find('"')? + s;
            tag[s..e].parse().ok()
        })
        .unwrap_or(0.0)
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

fn parse(bbox: &str, keep: &dyn Fn(&str) -> bool) -> Vec<Word> {
    let mut toks: Vec<Tok> = Vec::new();
    let (mut page, mut block, mut line) = (0usize, 0usize, 0usize);
    let mut rest = bbox;
    while let Some(i) = rest.find('<') {
        rest = &rest[i..];
        if rest.starts_with("<page ") {
            page += 1;
        } else if rest.starts_with("<block ") {
            block += 1;
        } else if rest.starts_with("<line ") {
            line += 1;
        } else if rest.starts_with("<word ") {
            let end = rest.find('>').unwrap_or(rest.len());
            let tag = &rest[..end];
            let body_end = rest.find("</word>").unwrap_or(end);
            let raw = unescape(rest.get(end + 1..body_end).unwrap_or(""));
            if !keep(&raw) {
                rest = &rest[1..];
                continue;
            }
            toks.push(Tok {
                raw,
                block,
                line,
                page,
                x0: attr(tag, "xMin"),
                x1: attr(tag, "xMax"),
                y1: attr(tag, "yMax"),
            });
        }
        rest = &rest[1..];
    }
    // visual lines
    let mut vl = 0;
    for k in 0..toks.len() {
        if k > 0 {
            let (p, t) = (&toks[k - 1], &toks[k]);
            if t.page != p.page || (t.y1 - p.y1).abs() > 6.0 || t.x0 < p.x1 - 1.0 {
                vl += 1;
            }
        }
        toks[k].line = vl;
    }
    // split blocks at indented lines
    let mut firsts: Vec<(usize, usize, f64)> = Vec::new(); // (line, block, x0)
    for t in &toks {
        if firsts.last().is_none_or(|f| f.0 != t.line) {
            firsts.push((t.line, t.block, t.x0));
        }
    }
    let mut blk_min = std::collections::HashMap::<usize, f64>::new();
    for &(_, b, x) in &firsts {
        let e = blk_min.entry(b).or_insert(f64::MAX);
        *e = e.min(x);
    }
    let mut sub = std::collections::HashMap::<usize, usize>::new();
    let mut ids = std::collections::HashMap::<(usize, usize), usize>::new();
    let mut line_block = std::collections::HashMap::<usize, usize>::new();
    for &(l, b, x) in &firsts {
        let m = blk_min[&b];
        let s = match sub.get(&b) {
            None => 0,
            Some(&s) if x > m + 4.0 && x < m + 40.0 => s + 1,
            Some(&s) => s,
        };
        sub.insert(b, s);
        let n = ids.len();
        let id = *ids.entry((b, s)).or_insert(n);
        line_block.insert(l, id);
    }
    for t in &mut toks {
        t.block = line_block[&t.line];
    }
    // words with their breaks; a line-end hyphen joins the next line's first word
    let hyphen_end = |s: &str| {
        let mut cs = s.chars().rev();
        matches!(cs.next(), Some('-' | '‐' | '\u{ad}'))
            && cs.next().is_some_and(char::is_alphabetic)
    };
    let mut words = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        let t = &toks[i];
        let (b, l) = (t.block, t.line);
        let mut k = key(&t.raw);
        let start = i == 0 || toks[i - 1].line != l;
        let mut breaks = if start { vec![0] } else { Vec::new() };
        while i + 1 < toks.len()
            && toks[i + 1].line != toks[i].line
            && hyphen_end(&toks[i].raw)
            && !key(&toks[i + 1].raw).is_empty()
            && toks[i + 1]
                .raw
                .chars()
                .next()
                .is_some_and(|c| c.is_alphabetic() && c.is_lowercase())
        {
            i += 1;
            breaks.push(k.len());
            k.push_str(&key(&toks[i].raw));
        }
        if !k.is_empty() {
            words.push(Word {
                key: k,
                page: t.page,
                block: b,
                line: l,
                breaks,
            });
        }
        i += 1;
    }
    words
}

/// LCS matches between `a[i0..i1]` and `b[j0..j1]`, written into `amap`.
fn lcs(
    a: &[&str],
    b: &[&str],
    (i0, i1): (usize, usize),
    (j0, j1): (usize, usize),
    amap: &mut [Option<usize>],
) {
    let (n, m) = (i1.saturating_sub(i0), j1.saturating_sub(j0));
    if n == 0 || m == 0 || n * m > 4_000_000 {
        return;
    }
    let w = m + 1;
    let mut t = vec![0u32; (n + 1) * w];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            t[i * w + j] = if a[i0 + i] == b[j0 + j] {
                t[(i + 1) * w + j + 1] + 1
            } else {
                t[(i + 1) * w + j].max(t[i * w + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if a[i0 + i] == b[j0 + j] {
            amap[i0 + i] = Some(j0 + j);
            i += 1;
            j += 1;
        } else if t[(i + 1) * w + j] >= t[i * w + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
}

/// `amap[i] = Some(j)` for aligned equal keys.
fn align(a: &[&str], b: &[&str]) -> Vec<Option<usize>> {
    const K: usize = 5;
    fn grams<'a>(
        x: &[&'a str],
        k: usize,
    ) -> std::collections::HashMap<Vec<&'a str>, Option<usize>> {
        let mut c = std::collections::HashMap::new();
        for i in 0..(x.len() + 1).saturating_sub(k) {
            c.entry(x[i..i + k].to_vec())
                .and_modify(|v| *v = None)
                .or_insert(Some(i));
        }
        c
    }
    let (ga, gb) = (grams(a, K), grams(b, K));
    let mut pairs: Vec<(usize, usize)> = ga
        .iter()
        .filter_map(|(g, i)| Some(((*i)?, gb.get(g).copied().flatten()?)))
        .collect();
    pairs.sort_unstable();
    // longest increasing chain in j
    let mut tails: Vec<usize> = Vec::new();
    let mut tidx: Vec<usize> = Vec::new();
    let mut prev = vec![None; pairs.len()];
    for (n, &(_, j)) in pairs.iter().enumerate() {
        let p = tails.partition_point(|&t| t < j);
        if p == tails.len() {
            tails.push(j);
            tidx.push(n);
        } else {
            tails[p] = j;
            tidx[p] = n;
        }
        prev[n] = if p > 0 { Some(tidx[p - 1]) } else { None };
    }
    let mut chain = Vec::new();
    let mut n = tidx.last().copied();
    while let Some(k) = n {
        chain.push(pairs[k]);
        n = prev[k];
    }
    chain.reverse();
    let mut amap = vec![None; a.len()];
    let (mut pi, mut pj) = (0, 0);
    for (i, j) in chain {
        if i < pi || j < pj {
            continue;
        }
        lcs(a, b, (pi, i), (pj, j), &mut amap);
        for d in 0..K {
            amap[i + d] = Some(j + d);
        }
        pi = i + K;
        pj = j + K;
    }
    lcs(a, b, (pi, a.len()), (pj, b.len()), &mut amap);
    amap
}

/// The paragraph line-break agreement of folio's PDF with the reference's.
pub fn agreement(reference: &str, folio: &str) -> ParBreaks {
    agreement_of(reference, folio, &|_| true)
}

/// [`agreement`] over the words `keep` accepts only (the others are dropped before
/// the visual lines are rebuilt). `difftest math` keeps the text words: a formula's
/// glyphs come out of pdftotext in an order decided by sub-bp position noise, and its
/// scripts, fractions and limits make visual lines of their own.
pub fn agreement_of(reference: &str, folio: &str, keep: &dyn Fn(&str) -> bool) -> ParBreaks {
    let (a, b) = (parse(reference, keep), parse(folio, keep));
    let ka: Vec<&str> = a.iter().map(|w| w.key.as_str()).collect();
    let kb: Vec<&str> = b.iter().map(|w| w.key.as_str()).collect();
    let amap = align(&ka, &kb);
    let mut blocks = std::collections::BTreeMap::<usize, Vec<usize>>::new();
    for (i, w) in a.iter().enumerate() {
        blocks.entry(w.block).or_default().push(i);
    }
    let mut out = ParBreaks::default();
    let show = std::env::var_os("FOLIO_PARBREAK_SHOW").is_some();
    for idxs in blocks.values() {
        let lines_a: std::collections::HashSet<usize> = idxs.iter().map(|&i| a[i].line).collect();
        let js: Vec<Option<usize>> = idxs.iter().map(|&i| amap[i]).collect();
        let all = js.iter().all(Option::is_some);
        let mut multi = lines_a.len() >= 2;
        if all {
            let lines_b: std::collections::HashSet<usize> =
                js.iter().flatten().map(|&j| b[j].line).collect();
            multi = multi || lines_b.len() >= 2;
        }
        if !multi {
            continue;
        }
        out.paragraphs += 1;
        let Some(Some(j0)) = js.first().copied() else {
            continue;
        };
        if !all || js.iter().enumerate().any(|(t, j)| *j != Some(j0 + t)) {
            continue;
        }
        out.matched += 1;
        let collect = |words: &[Word], ix: &mut dyn Iterator<Item = usize>| {
            let mut s = std::collections::BTreeSet::new();
            for (t, i) in ix.enumerate() {
                for &o in &words[i].breaks {
                    if !(t == 0 && o == 0) {
                        s.insert((t, o));
                    }
                }
            }
            s
        };
        let ba = collect(&a, &mut idxs.iter().copied());
        let bb = collect(&b, &mut (j0..j0 + idxs.len()));
        if ba == bb {
            out.agree += 1;
        } else if show {
            show_paragraph(&a, idxs, &b, j0);
        }
    }
    out
}

/// Prints one disagreeing paragraph to stderr (`FOLIO_PARBREAK_SHOW=1`): the reference's
/// and folio's lines, `|` between lines, with each output's page.
fn show_paragraph(a: &[Word], idxs: &[usize], b: &[Word], j0: usize) {
    let lines = |words: &[Word], ix: &mut dyn Iterator<Item = usize>| {
        let mut s = String::new();
        for (t, i) in ix.enumerate() {
            let w = &words[i];
            let mut prev = 0;
            for &o in &w.breaks {
                if !(t == 0 && o == 0) {
                    s.push_str(&w.key[prev..o]);
                    s.push_str(if o == 0 { "| " } else { "-| " });
                }
                prev = o;
            }
            s.push_str(&w.key[prev..]);
            s.push(' ');
        }
        s
    };
    eprintln!(
        "parbreak: ref p{} / folio p{}\n  ref:   {}\n  folio: {}",
        a[idxs[0]].page,
        b[j0].page,
        lines(a, &mut idxs.iter().copied()),
        lines(b, &mut (j0..j0 + idxs.len()))
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    fn page(lines: &[(f64, &[&str])]) -> String {
        let mut s = String::from("<page width=\"600\" height=\"800\">\n<block xMin=\"0\">\n");
        for (y, ws) in lines {
            s.push_str("<line xMin=\"0\">\n");
            let mut x = 72.0;
            for w in *ws {
                let _ = writeln!(
                    s,
                    "<word xMin=\"{x}\" yMin=\"{}\" xMax=\"{}\" yMax=\"{y}\">{w}</word>",
                    y - 8.0,
                    x + 30.0
                );
                x += 35.0;
            }
            s.push_str("</line>\n");
        }
        s + "</block>\n</page>\n"
    }

    // SPEC §9.2: paragraphs agree when their lines break at the same words; a hyphen
    // break joins the word.
    #[test]
    fn s9_2_paragraph_break_agreement() {
        let words = [
            "alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta",
        ];
        let r = page(&[(100.0, &words[..4]), (112.0, &words[4..])]);
        assert_eq!(
            agreement(&r, &r),
            ParBreaks {
                paragraphs: 1,
                matched: 1,
                agree: 1
            }
        );
        let f = page(&[(100.0, &words[..5]), (112.0, &words[5..])]);
        let o = agreement(&r, &f);
        assert_eq!((o.paragraphs, o.matched, o.agree), (1, 1, 0));
        let h = page(&[
            (100.0, &["alpha", "beta", "gamma", "del-"]),
            (112.0, &["ta", "epsilon", "zeta", "eta", "theta"]),
        ]);
        let o = agreement(&h, &h);
        assert_eq!((o.matched, o.agree), (1, 1));
        assert!(
            (ParBreaks {
                paragraphs: 2,
                matched: 2,
                agree: 1
            }
            .percent()
                - 50.0)
                .abs()
                < 1e-9
        );
    }
}
