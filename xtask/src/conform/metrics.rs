//! The SPEC §9.2 metrics, as pure functions over extracted text and rendered pages.
//!
//! Everything here is deterministic and independent of the external tools, so it is
//! unit-tested directly (`cargo test -p xtask`).

use std::collections::BTreeMap;
use std::collections::HashMap;

// ------------------------------------------------------------------------------ text

/// Normalise `pdftotext` output (raw reading-order mode) into words:
/// * ligature code points are expanded (`ﬁ` → `fi`), so a font that has the glyph and
///   one that doesn't compare equal;
/// * a word that ends a line with `-` is joined with the first word of the next line
///   when that starts with a lowercase letter (undoes hyphenation, which depends on
///   line breaks rather than on the text);
/// * form feeds (page breaks) count as whitespace.
pub fn words(text: &str) -> Vec<String> {
    let text = expand_ligatures(text);
    let mut out: Vec<String> = Vec::new();
    let mut pending_hyphen = false;
    for line in text.split(['\n', '\x0c']) {
        let mut first = true;
        for w in line.split_whitespace() {
            if first && pending_hyphen && w.chars().next().is_some_and(char::is_lowercase) {
                if let Some(last) = out.last_mut() {
                    last.pop(); // the '-'
                    last.push_str(w);
                    first = false;
                    continue;
                }
            }
            first = false;
            out.push(w.to_string());
        }
        if !first || !line.trim().is_empty() {
            pending_hyphen = out.last().is_some_and(|w| w.len() > 1 && w.ends_with('-'));
        }
    }
    out
}

fn expand_ligatures(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\u{fb00}' => out.push_str("ff"),
            '\u{fb01}' => out.push_str("fi"),
            '\u{fb02}' => out.push_str("fl"),
            '\u{fb03}' => out.push_str("ffi"),
            '\u{fb04}' => out.push_str("ffl"),
            '\u{fb05}' | '\u{fb06}' => out.push_str("st"),
            c => out.push(c),
        }
    }
    out
}

/// Insert/delete edit distance (so `2·LCS = n + m − d`), by Myers' O((n+m)·D) algorithm.
/// Returns `None` if the distance exceeds `max_d`, which bounds the run time when the
/// two texts are far apart.
pub fn edit_distance<T: PartialEq>(a: &[T], b: &[T], max_d: usize) -> Option<usize> {
    let pre = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let (a, b) = (&a[pre..], &b[pre..]);
    let suf = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (a, b) = (&a[..a.len() - suf], &b[..b.len() - suf]);
    let (n, m) = (a.len(), b.len());
    if n == 0 || m == 0 {
        return (n + m <= max_d).then_some(n + m);
    }
    let max = max_d.min(n + m);
    let off = max + 1;
    let mut v = vec![0usize; 2 * max + 3];
    for d in 0..=max {
        // k ranges over -d..=d in steps of 2; idx = k + off.
        let mut idx = off - d;
        while idx <= off + d {
            let mut x = if idx == off - d || (idx != off + d && v[idx - 1] < v[idx + 1]) {
                v[idx + 1]
            } else {
                v[idx - 1] + 1
            };
            // y = x - k = x - (idx - off); x + off >= idx always holds on a valid path.
            let mut y = (x + off).wrapping_sub(idx);
            while x < n && y < m && a[x] == b[y] {
                x += 1;
                y += 1;
            }
            v[idx] = x;
            if x >= n && y >= m {
                return Some(d);
            }
            idx += 2;
        }
    }
    None
}

/// Word-level similarity ratio, `2·matches / (n + m)` (difflib's ratio, on words).
/// Ratios below `floor` are not computed exactly: the result is then `(floor, false)`
/// meaning "below floor".
pub fn text_ratio(oracle: &[String], cand: &[String], floor: f64) -> (f64, bool) {
    let total = oracle.len() + cand.len();
    if total == 0 {
        return (1.0, true);
    }
    // Map words to ids so the inner loop compares integers.
    let mut ids: HashMap<&str, u32> = HashMap::new();
    let mut a = Vec::with_capacity(oracle.len());
    let mut b = Vec::with_capacity(cand.len());
    for (src, dst) in [(oracle, &mut a), (cand, &mut b)] {
        for w in src {
            let next = ids.len() as u32;
            dst.push(*ids.entry(w.as_str()).or_insert(next));
        }
    }
    let max_d = ((1.0 - floor) * total as f64).ceil() as usize;
    match edit_distance(&a, &b, max_d) {
        Some(d) => (1.0 - d as f64 / total as f64, true),
        None => (floor, false),
    }
}

// ---------------------------------------------------------------------------- layout

/// Per-page count of non-blank lines in `pdftotext -layout` output. Pages are
/// separated by form feeds; pdftotext ends every page with one.
pub fn page_line_counts(layout: &str) -> Vec<usize> {
    let mut pages: Vec<&str> = layout.split('\x0c').collect();
    if pages.last().is_some_and(|p| p.trim().is_empty()) {
        pages.pop();
    }
    pages
        .iter()
        .map(|p| p.lines().filter(|l| !l.trim().is_empty()).count())
        .collect()
}

/// Layout check: equal page counts and every page's line count within ±`tol`.
/// Returns `Ok(())` or a short reason.
pub fn layout_check(oracle: &[usize], cand: &[usize], tol: usize) -> Result<(), String> {
    if oracle.len() != cand.len() {
        return Err(format!("pages {}≠{}", cand.len(), oracle.len()));
    }
    for (i, (o, c)) in oracle.iter().zip(cand).enumerate() {
        if o.abs_diff(*c) > tol {
            return Err(format!("p{} lines {c}≠{o}", i + 1));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------- visual

/// An 8-bit grayscale image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gray {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

/// Parse a binary PGM (`P5`, maxval 255), as written by `mutool draw -c gray`.
pub fn parse_pgm(data: &[u8]) -> Option<Gray> {
    let mut pos = 0;
    let mut fields = Vec::new();
    // Header: magic, width, height, maxval; '#' comments allowed between fields.
    while fields.len() < 4 {
        while pos < data.len() && data[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if data.get(pos) == Some(&b'#') {
            while pos < data.len() && data[pos] != b'\n' {
                pos += 1;
            }
            continue;
        }
        let start = pos;
        while pos < data.len() && !data[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if start == pos {
            return None;
        }
        fields.push(std::str::from_utf8(&data[start..pos]).ok()?);
    }
    pos += 1; // single whitespace after maxval
    if fields[0] != "P5" || fields[3] != "255" {
        return None;
    }
    let w: usize = fields[1].parse().ok()?;
    let h: usize = fields[2].parse().ok()?;
    let px = data.get(pos..pos + w * h)?.to_vec();
    Some(Gray { w, h, px })
}

/// Mean SSIM (Wang et al. 2004) with a 7×7 uniform window, stride 1, sample
/// covariance, K1 = 0.01, K2 = 0.03, L = 255. These are scikit-image's
/// `structural_similarity` defaults, so values are comparable with that tool.
/// Images of different size score 0.
pub fn ssim(a: &Gray, b: &Gray) -> f64 {
    const W: usize = 7;
    if a.w != b.w || a.h != b.h {
        return 0.0;
    }
    if a.w < W || a.h < W {
        return if a.px == b.px { 1.0 } else { 0.0 };
    }
    let (w, h) = (a.w, a.h);
    let stride = w + 1;
    // Integral images of x, y, x², y², xy (u64: 255²·w·h fits easily).
    let mut ix = vec![0u64; stride * (h + 1)];
    let mut iy = ix.clone();
    let mut ixx = ix.clone();
    let mut iyy = ix.clone();
    let mut ixy = ix.clone();
    for r in 0..h {
        let (mut sx, mut sy, mut sxx, mut syy, mut sxy) = (0u64, 0u64, 0u64, 0u64, 0u64);
        for c in 0..w {
            let x = u64::from(a.px[r * w + c]);
            let y = u64::from(b.px[r * w + c]);
            sx += x;
            sy += y;
            sxx += x * x;
            syy += y * y;
            sxy += x * y;
            let i = (r + 1) * stride + c + 1;
            let up = r * stride + c + 1;
            ix[i] = ix[up] + sx;
            iy[i] = iy[up] + sy;
            ixx[i] = ixx[up] + sxx;
            iyy[i] = iyy[up] + syy;
            ixy[i] = ixy[up] + sxy;
        }
    }
    let rect = |img: &[u64], r: usize, c: usize| -> f64 {
        let (r1, c1) = (r + W, c + W);
        (img[r1 * stride + c1] + img[r * stride + c] - img[r * stride + c1] - img[r1 * stride + c])
            as f64
    };
    let n = (W * W) as f64;
    let cov_norm = n / (n - 1.0);
    let c1 = (0.01f64 * 255.0).powi(2);
    let c2 = (0.03f64 * 255.0).powi(2);
    let mut total = 0.0;
    let mut count = 0usize;
    for r in 0..=h - W {
        for c in 0..=w - W {
            let ux = rect(&ix, r, c) / n;
            let uy = rect(&iy, r, c) / n;
            let vx = cov_norm * (rect(&ixx, r, c) / n - ux * ux);
            let vy = cov_norm * (rect(&iyy, r, c) / n - uy * uy);
            let vxy = cov_norm * (rect(&ixy, r, c) / n - ux * uy);
            total += ((2.0 * ux * uy + c1) * (2.0 * vxy + c2))
                / ((ux * ux + uy * uy + c1) * (vx + vy + c2));
            count += 1;
        }
    }
    total / count as f64
}

// ------------------------------------------------------------------------- structure

/// Words that introduce a cross-reference (`See Figure 2`, `Eqs. (1)`, `page 6`).
const REF_WORDS: &[&str] = &[
    "figure",
    "figures",
    "fig.",
    "figs.",
    "table",
    "tables",
    "tab.",
    "section",
    "sections",
    "sec.",
    "§",
    "chapter",
    "chapters",
    "part",
    "appendix",
    "equation",
    "equations",
    "eq.",
    "eqs.",
    "theorem",
    "lemma",
    "definition",
    "corollary",
    "proposition",
    "example",
    "remark",
    "listing",
    "algorithm",
    "page",
    "pages",
    "p.",
    "pp.",
    "item",
    "footnote",
];

/// Strip a TOC tail (dot leaders and a trailing page number) from a heading line.
fn strip_toc_tail(line: &str) -> String {
    let mut toks: Vec<&str> = line.split_whitespace().collect();
    while toks.len() > 2 && toks.last().is_some_and(|t| t.chars().all(|c| c == '.')) {
        toks.pop();
    }
    if toks.len() > 2
        && toks.last().is_some_and(|t| {
            t.chars().all(|c| c.is_ascii_digit()) || t.chars().all(|c| "ivxlcdm".contains(c))
        })
    {
        toks.pop();
    }
    while toks.len() > 2 && toks.last().is_some_and(|t| t.chars().all(|c| c == '.')) {
        toks.pop();
    }
    toks.join(" ")
}

fn is_section_number(t: &str) -> bool {
    let t = t.strip_suffix('.').unwrap_or(t);
    let mut parts = t.split('.');
    let Some(first) = parts.next() else {
        return false;
    };
    let first_ok =
        (!first.is_empty() && first.chars().all(|c| c.is_ascii_digit()) && first.len() <= 3)
            || (first.len() == 1 && first.chars().all(|c| c.is_ascii_uppercase()));
    let rest: Vec<&str> = parts.collect();
    first_ok
        && rest.len() <= 4
        && rest.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        // A bare capital letter is a heading number only in "A Extra"-style appendix lines;
        // require a following capitalised word (checked by the caller).
        && (first.chars().all(|c| c.is_ascii_digit()) || !rest.is_empty() || t.len() == 1)
}

/// A heading or TOC/LOF/LOT entry: a line of `pdftotext -layout` output that starts with
/// a section number (`2`, `1.1.1`, `A`, `A.1`) followed by a capitalised word, or with
/// `Chapter`/`Part`/`Appendix` and a number. Long lines are prose, not headings.
fn heading(line: &str) -> Option<String> {
    let toks: Vec<&str> = line.split_whitespace().collect();
    if toks.len() < 2 || toks.len() > 16 {
        return None;
    }
    let caps = |t: &str| t.chars().next().is_some_and(char::is_uppercase);
    let ok = match *toks.first()? {
        "Chapter" | "Part" | "Appendix" | "CHAPTER" | "PART" | "APPENDIX" => toks.len() <= 4,
        t if is_section_number(t) => caps(toks[1]) && toks[1].chars().any(char::is_alphabetic),
        _ => false,
    };
    ok.then(|| strip_toc_tail(&toks.join(" ")))
}

/// Trim punctuation that follows a reference (`2,` `(1).` `6;`).
fn trim_ref(t: &str) -> &str {
    t.trim_end_matches([',', '.', ';', ':', '!', '?'])
}

/// Extract the structural strings of a document (SPEC §9.2 `structure`), as a sorted
/// multiset. This is a text-level approximation; see tests/conformance/README.md:
/// * `heading: …` — numbered headings and TOC/LOF/LOT entries (from layout text);
/// * `ref: …` — a reference word followed by a number (`Figure 2`, `page 6`, `Eqs. (1)`);
/// * `eqno: (n)` — a parenthesised equation number standing alone as a word;
/// * `cite: […]` / `cite: (… 1994 …)` — numeric/alpha bracket cites and author-year cites;
/// * `unresolved: ??` — LaTeX's marker for an undefined reference or citation.
pub fn structure_items(raw: &str, layout: &str) -> Vec<String> {
    let mut items = Vec::new();
    for line in layout.lines() {
        if let Some(h) = heading(line.trim()) {
            items.push(format!("heading: {h}"));
        }
    }
    let raw = expand_ligatures(raw);
    let toks: Vec<&str> = raw.split_whitespace().collect();
    for (i, t) in toks.iter().enumerate() {
        let lower = t.to_lowercase();
        if REF_WORDS.contains(&lower.as_str()) {
            if let Some(next) = toks.get(i + 1) {
                let n = if next.starts_with("??") {
                    "??"
                } else {
                    trim_ref(next)
                };
                let starts_num = n
                    .trim_start_matches('(')
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_digit());
                if starts_num || n == "??" {
                    items.push(format!("ref: {t} {n}"));
                }
            }
        }
        let bare = trim_ref(t);
        if bare.len() > 2
            && bare.starts_with('(')
            && bare.ends_with(')')
            && bare[1..bare.len() - 1]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit())
            && bare[1..bare.len() - 1]
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.')
        {
            items.push(format!("eqno: {bare}"));
        }
        if t.contains("??") {
            items.push("unresolved: ??".to_string());
        }
    }
    // Bracket and author-year cites, scanned over the joined text so they may span lines.
    let flat = toks.join(" ");
    items.extend(
        delimited(&flat, '[', ']', 40, |s| {
            s.chars().any(char::is_alphanumeric)
        })
        .map(|s| format!("cite: [{s}]")),
    );
    items.extend(delimited(&flat, '(', ')', 80, has_year).map(|s| format!("cite: ({s})")));
    items.sort();
    items
}

fn has_year(s: &str) -> bool {
    let b = s.as_bytes();
    b.windows(4).enumerate().any(|(i, w)| {
        w.iter().all(u8::is_ascii_digit)
            && (w[0] == b'1' || w[0] == b'2')
            && (i == 0 || !b[i - 1].is_ascii_digit())
            && b.get(i + 4).is_none_or(|c| !c.is_ascii_digit())
    })
}

/// Contents of non-nested `open … close` spans of at most `max` bytes satisfying `keep`.
fn delimited<'a>(
    s: &'a str,
    open: char,
    close: char,
    max: usize,
    keep: impl Fn(&str) -> bool + 'a,
) -> impl Iterator<Item = &'a str> + 'a {
    let mut rest = s;
    std::iter::from_fn(move || loop {
        let start = rest.find(open)?;
        let after = &rest[start + open.len_utf8()..];
        let end = after.find(close);
        let inner_open = after.find(open);
        match end {
            Some(e) if inner_open.is_none_or(|o| o > e) && e <= max => {
                let inner = &after[..e];
                rest = &after[e + close.len_utf8()..];
                if keep(inner) {
                    return Some(inner);
                }
            }
            _ => rest = after,
        }
    })
}

/// Multiset difference: (in oracle but not candidate, in candidate but not oracle).
pub fn multiset_diff(oracle: &[String], cand: &[String]) -> (Vec<String>, Vec<String>) {
    let mut counts: BTreeMap<&str, i64> = BTreeMap::new();
    for o in oracle {
        *counts.entry(o).or_default() += 1;
    }
    for c in cand {
        *counts.entry(c).or_default() -= 1;
    }
    let mut missing = Vec::new();
    let mut extra = Vec::new();
    for (k, n) in counts {
        for _ in 0..n.unsigned_abs() {
            if n > 0 {
                missing.push(k.to_string());
            } else {
                extra.push(k.to_string());
            }
        }
    }
    (missing, extra)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Vec<String> {
        words(s)
    }

    #[test]
    fn words_dehyphenate_and_expand_ligatures() {
        assert_eq!(
            w("a hyphen-\nation \u{fb01}ne"),
            ["a", "hyphenation", "fine"]
        );
        // Capitalised continuation is a real compound, not hyphenation.
        assert_eq!(w("Jean-\nPaul"), ["Jean-", "Paul"]);
        assert_eq!(w("one\x0ctwo"), ["one", "two"]);
    }

    #[test]
    fn edit_distance_matches_lcs_definition() {
        let a: Vec<char> = "ABCABBA".chars().collect();
        let b: Vec<char> = "CBABAC".chars().collect();
        // LCS = 4 → d = 7 + 6 − 8 = 5 (Myers' paper example).
        assert_eq!(edit_distance(&a, &b, 100), Some(5));
        assert_eq!(edit_distance(&a, &b, 4), None);
        assert_eq!(edit_distance(&a, &a, 0), Some(0));
        assert_eq!(edit_distance::<char>(&[], &b, 10), Some(6));
    }

    #[test]
    fn edit_distance_agrees_with_dp_on_random_inputs() {
        fn dp(a: &[u8], b: &[u8]) -> usize {
            let mut t = vec![vec![0usize; b.len() + 1]; a.len() + 1];
            for (i, x) in a.iter().enumerate() {
                for (j, y) in b.iter().enumerate() {
                    t[i + 1][j + 1] = if x == y {
                        t[i][j] + 1
                    } else {
                        t[i][j + 1].max(t[i + 1][j])
                    };
                }
            }
            a.len() + b.len() - 2 * t[a.len()][b.len()]
        }
        let mut seed = 0x2545_f491_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..500 {
            let la = (next() % 12) as usize;
            let lb = (next() % 12) as usize;
            let a: Vec<u8> = (0..la).map(|_| (next() % 3) as u8).collect();
            let b: Vec<u8> = (0..lb).map(|_| (next() % 3) as u8).collect();
            assert_eq!(edit_distance(&a, &b, 100), Some(dp(&a, &b)), "{a:?} {b:?}");
        }
    }

    #[test]
    fn text_ratio_bounds() {
        let a = w("the quick brown fox jumps");
        let b = w("the quick red fox jumps");
        let (r, exact) = text_ratio(&a, &b, 0.5);
        assert!(exact);
        assert!((r - 0.8).abs() < 1e-9, "{r}");
        assert_eq!(text_ratio(&a, &[], 0.9), (0.9, false));
        assert_eq!(text_ratio(&[], &[], 0.9), (1.0, true));
    }

    #[test]
    fn layout_counts_lines_per_page() {
        let t = "a\n\n b\x0c\n c\x0c";
        assert_eq!(page_line_counts(t), [2, 1]);
        assert!(layout_check(&[10, 5], &[11, 4], 1).is_ok());
        assert_eq!(
            layout_check(&[10, 5], &[10, 7], 1),
            Err("p2 lines 7≠5".into())
        );
        assert_eq!(layout_check(&[10], &[10, 1], 1), Err("pages 2≠1".into()));
    }

    #[test]
    fn pgm_and_ssim() {
        let img = parse_pgm(b"P5\n# c\n3 2\n255\n\x00\x01\x02\x03\x04\x05").expect("valid pgm");
        assert_eq!((img.w, img.h), (3, 2));
        assert_eq!(img.px, [0, 1, 2, 3, 4, 5]);

        let mk = |f: &dyn Fn(usize, usize) -> u8| Gray {
            w: 32,
            h: 32,
            px: (0..32 * 32).map(|i| f(i % 32, i / 32)).collect(),
        };
        let a = mk(&|x, y| ((x * 7 + y * 13) % 256) as u8);
        assert!((ssim(&a, &a) - 1.0).abs() < 1e-12);
        let noisy = mk(&|x, y| ((x * 7 + y * 13) % 256) as u8 ^ (((x * y) % 3) as u8 * 40));
        let s = ssim(&a, &noisy);
        assert!(s < 0.95 && s > 0.0, "{s}");
        let white = mk(&|_, _| 255);
        assert!((ssim(&white, &white) - 1.0).abs() < 1e-12);
        let other = Gray {
            w: 31,
            h: 32,
            px: vec![0; 31 * 32],
        };
        assert!(ssim(&a, &other).abs() < f64::EPSILON);
    }

    #[test]
    fn structure_extracts_headings_refs_and_cites() {
        let layout = "Contents\n1 Introduction            4\n  1.1 Background . . . .   4\n\
                      Chapter 1\n1.1      Background\nThis is prose with 2 Words in it and more words here ok\n";
        let raw = "See Chapter 2 on page 6. Eqs. (1) and (2), Fig. ?? cites [3, 4] \
                   and (Lamport, 1994; Knuth, 1986) but not [x] (a).\n(1)";
        let items = structure_items(raw, layout);
        for want in [
            "heading: 1 Introduction",
            "heading: 1.1 Background",
            "heading: Chapter 1",
            "ref: Chapter 2",
            "ref: page 6",
            "ref: Eqs. (1)",
            "ref: Fig. ??",
            "unresolved: ??",
            "eqno: (1)",
            "eqno: (2)",
            "cite: [3, 4]",
            "cite: [x]",
            "cite: (Lamport, 1994; Knuth, 1986)",
        ] {
            assert!(
                items.iter().any(|i| i == want),
                "missing {want:?} in {items:#?}"
            );
        }
        assert_eq!(
            items
                .iter()
                .filter(|i| *i == "heading: 1.1 Background")
                .count(),
            2
        );
        assert!(!items.iter().any(|i| i.contains("prose")));
        assert!(!items.iter().any(|i| i == "cite: (a)"));
    }

    #[test]
    fn multiset_diff_counts() {
        let s = |v: &[&str]| v.iter().map(ToString::to_string).collect::<Vec<_>>();
        let (m, e) = multiset_diff(&s(&["a", "a", "b"]), &s(&["a", "c"]));
        assert_eq!(m, ["a", "b"]);
        assert_eq!(e, ["c"]);
    }
}
