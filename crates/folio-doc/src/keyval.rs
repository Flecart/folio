//! A structured `key=value` list parser (SPEC §5.8), shared by the package modules
//! that take keyval options (tcolorbox, adjustbox, caption, enumitem, ...).
//!
//! The rules are those of the `keyval`/`pgfkeys` packages on an option list:
//! - items are separated by commas at brace depth 0;
//! - an item is `key` or `key=value`, split at its first `=` at brace depth 0;
//! - spaces around keys and values are removed, and then **one** pair of braces enclosing
//!   the whole value is stripped (`title={a, b}` has the value `a, b`);
//! - empty items (`a,,b`, a trailing comma) are skipped.
//!
//! Lists are made of [`Piece`]s so that the same parser works on plain strings and on
//! the builder's AST nodes: text pieces are scanned for `,` `=` `{` `}`, and opaque
//! pieces (a command, a group) are kept whole inside the current key or value.

/// One piece of an option list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece<T> {
    /// Text, scanned for separators.
    Text(String),
    /// Anything else (kept whole).
    Opaque(T),
}

/// One `key[=value]` item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item<T> {
    /// The key, trimmed (its opaque pieces are dropped; a key is text).
    pub key: String,
    /// The value's pieces (`None` when there is no `=`).
    pub value: Option<Vec<Piece<T>>>,
}

impl<T> Item<T> {
    /// The value as text (opaque pieces dropped); `None` if there is no value.
    pub fn text(&self) -> Option<String> {
        self.value.as_ref().map(|v| {
            v.iter()
                .filter_map(|p| match p {
                    Piece::Text(t) => Some(t.as_str()),
                    Piece::Opaque(_) => None,
                })
                .collect()
        })
    }
}

/// Parses a plain-string option list.
pub fn parse_str(s: &str) -> Vec<Item<()>> {
    parse(vec![Piece::Text(s.to_string())])
}

/// Parses a plain-string option list into `(key, value)` pairs; a key without `=` has
/// the empty value (`a=1, b={x,y}, c` → `[("a","1"), ("b","x,y"), ("c","")]`).
pub fn pairs(s: &str) -> Vec<(String, String)> {
    parse_str(s)
        .into_iter()
        .map(|i| {
            let v = i.text().unwrap_or_default();
            (i.key, v)
        })
        .collect()
}

/// Parses an option list made of pieces.
pub fn parse<T: Clone>(pieces: Vec<Piece<T>>) -> Vec<Item<T>> {
    let mut items: Vec<Item<T>> = Vec::new();
    // current item: key pieces, value pieces (after `=`)
    let mut key: Vec<Piece<T>> = Vec::new();
    let mut val: Option<Vec<Piece<T>>> = None;
    let mut depth = 0usize;
    let mut buf = String::new();
    fn flush<T>(buf: &mut String, key: &mut Vec<Piece<T>>, val: &mut Option<Vec<Piece<T>>>) {
        if !buf.is_empty() {
            let t = Piece::Text(std::mem::take(buf));
            match val {
                Some(v) => v.push(t),
                None => key.push(t),
            }
        }
    }
    let finish = |key: Vec<Piece<T>>, val: Option<Vec<Piece<T>>>, items: &mut Vec<Item<T>>| {
        let k: String = key
            .iter()
            .filter_map(|p| match p {
                Piece::Text(t) => Some(t.as_str()),
                Piece::Opaque(_) => None,
            })
            .collect::<String>()
            .trim()
            .to_string();
        let k = strip_braces(&k).trim().to_string();
        if k.is_empty() && val.is_none() {
            return;
        }
        items.push(Item {
            key: k,
            value: val.map(clean_value),
        });
    };
    for p in pieces {
        match p {
            Piece::Opaque(o) => {
                flush(&mut buf, &mut key, &mut val);
                match &mut val {
                    Some(v) => v.push(Piece::Opaque(o)),
                    None => key.push(Piece::Opaque(o)),
                }
            }
            Piece::Text(t) => {
                for c in t.chars() {
                    match c {
                        '{' => {
                            depth += 1;
                            buf.push(c);
                        }
                        '}' => {
                            depth = depth.saturating_sub(1);
                            buf.push(c);
                        }
                        ',' if depth == 0 => {
                            flush(&mut buf, &mut key, &mut val);
                            finish(std::mem::take(&mut key), val.take(), &mut items);
                        }
                        '=' if depth == 0 && val.is_none() => {
                            flush(&mut buf, &mut key, &mut val);
                            val = Some(Vec::new());
                        }
                        _ => buf.push(c),
                    }
                }
            }
        }
    }
    flush(&mut buf, &mut key, &mut val);
    finish(key, val, &mut items);
    items
}

/// Trims the value and strips one pair of braces around the whole of it.
fn clean_value<T>(mut v: Vec<Piece<T>>) -> Vec<Piece<T>> {
    // trim leading/trailing whitespace of the text pieces at the ends
    if let Some(Piece::Text(t)) = v.first_mut() {
        *t = t.trim_start().to_string();
    }
    if let Some(Piece::Text(t)) = v.last_mut() {
        *t = t.trim_end().to_string();
    }
    v.retain(|p| !matches!(p, Piece::Text(t) if t.is_empty()));
    // one pair of braces enclosing everything
    if let (Some(Piece::Text(a)), Some(Piece::Text(_))) = (v.first(), v.last()) {
        if a.starts_with('{') {
            let single = v.len() == 1;
            let whole = if single {
                match &v[0] {
                    Piece::Text(t) => {
                        let s = strip_braces(t);
                        (s.len() != t.len()).then(|| s.to_string())
                    }
                    Piece::Opaque(_) => None,
                }
            } else {
                None
            };
            if let Some(s) = whole {
                return vec![Piece::Text(s)];
            }
            if !single && encloses(&v) {
                if let Some(Piece::Text(t)) = v.first_mut() {
                    t.remove(0);
                }
                if let Some(Piece::Text(t)) = v.last_mut() {
                    t.pop();
                }
                v.retain(|p| !matches!(p, Piece::Text(t) if t.is_empty()));
            }
        }
    }
    v
}

/// `true` if the opening brace of the first piece closes at the very end of the last.
fn encloses<T>(v: &[Piece<T>]) -> bool {
    let n = v.len();
    let mut depth = 0i32;
    for (i, p) in v.iter().enumerate() {
        if let Piece::Text(t) = p {
            let m = t.chars().count();
            for (j, c) in t.chars().enumerate() {
                match c {
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 && !(i == n - 1 && j == m - 1) {
                            return false;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    depth == 0 && matches!(v.last(), Some(Piece::Text(t)) if t.ends_with('}'))
}

/// Strips one pair of braces if they enclose the whole (balanced) string.
pub fn strip_braces(s: &str) -> &str {
    let t = s.trim();
    if t.len() >= 2 && t.starts_with('{') && t.ends_with('}') {
        let inner = &t[1..t.len() - 1];
        let mut depth = 0i32;
        for c in inner.chars() {
            match c {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth < 0 {
                        return t;
                    }
                }
                _ => {}
            }
        }
        if depth == 0 {
            return inner;
        }
    }
    t
}

/// A decimal factor (`0.85`, `.5`, `2`) as 16.16 fixed point, TeX's `round_decimals`.
pub fn parse_factor(v: &str) -> Option<i32> {
    let v = v.trim();
    let (neg, v) = match v.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, v),
    };
    if v.is_empty()
        || !v.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        || v.matches('.').count() > 1
    {
        return None;
    }
    let (i, f) = v.split_once('.').unwrap_or((v, ""));
    let int: i32 = if i.is_empty() { 0 } else { i.parse().ok()? };
    if int > 16383 {
        return None;
    }
    let frac = folio_layout::scaled::round_decimals(f);
    let r = int * 65536 + frac;
    Some(if neg { -r } else { r })
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn kv(s: &str) -> Vec<(String, Option<String>)> {
        parse_str(s)
            .into_iter()
            .map(|i| {
                let t = i.text();
                (i.key, t)
            })
            .collect()
    }

    #[test]
    fn s5_8_keyval_basic_items() {
        assert_eq!(
            kv("colback=white, boxrule = 0.5mm ,breakable"),
            vec![
                ("colback".into(), Some("white".into())),
                ("boxrule".into(), Some("0.5mm".into())),
                ("breakable".into(), None),
            ]
        );
    }

    #[test]
    fn s5_8_keyval_braces_protect_commas_and_are_stripped_once() {
        assert_eq!(
            kv("title={a, b=c},x={{y}}"),
            vec![
                ("title".into(), Some("a, b=c".into())),
                ("x".into(), Some("{y}".into())),
            ]
        );
    }

    #[test]
    fn s5_8_keyval_empty_items_skipped_and_first_equals_splits() {
        assert_eq!(kv(",a=b=c,, ,"), vec![("a".into(), Some("b=c".into()))]);
        assert_eq!(kv("k="), vec![("k".into(), Some(String::new()))]);
    }

    #[test]
    fn s5_8_keyval_opaque_pieces_stay_in_their_value() {
        let items = parse(vec![
            Piece::Text("title=".into()),
            Piece::Opaque(7),
            Piece::Text(" x, fonttitle=".into()),
            Piece::Opaque(8),
        ]);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].key, "title");
        assert_eq!(
            items[0].value,
            Some(vec![Piece::Opaque(7), Piece::Text(" x".into())])
        );
        assert_eq!(items[1].value, Some(vec![Piece::Opaque(8)]));
    }

    #[test]
    fn s5_8_keyval_pairs() {
        let kv = pairs("width=0.4\\textwidth, angle=30,clip, x={a,b}");
        assert_eq!(kv[0], ("width".into(), "0.4\\textwidth".into()));
        assert_eq!(kv[1], ("angle".into(), "30".into()));
        assert_eq!(kv[2], ("clip".into(), String::new()));
        assert_eq!(kv[3], ("x".into(), "a,b".into()));
        assert_eq!(kv.len(), 4);
    }

    #[test]
    fn s5_8_keyval_factor() {
        assert_eq!(parse_factor("0.85"), Some(55_706));
        assert_eq!(parse_factor(".5"), Some(32_768));
        assert_eq!(parse_factor("2"), Some(131_072));
        assert_eq!(parse_factor("-1"), Some(-65_536));
        assert_eq!(parse_factor("x"), None);
    }

    proptest! {
        // SPEC §5.8: the parser never panics, and keys hold no unbraced comma.
        #[test]
        fn s5_8_keyval_never_panics(s in ".{0,80}") {
            for i in parse_str(&s) {
                // a key given whole in braces (`{,}`) loses them, as LaTeX's keyval does
                if s.contains(&format!("{{{}}}", i.key)) {
                    continue;
                }
                let mut depth = 0i32;
                for c in i.key.chars() {
                    match c {
                        '{' => depth += 1,
                        // a stray `}` does not go below level 0, as in the parser
                        '}' => depth = (depth - 1).max(0),
                        ',' => prop_assert!(depth > 0, "unbraced comma in key {:?}", i.key),
                        _ => {}
                    }
                }
                prop_assert_eq!(i.key.trim(), i.key.as_str());
            }
        }

        // SPEC §5.8: a list printed from simple items parses back to the same items.
        #[test]
        fn s5_8_keyval_round_trip(
            items in proptest::collection::vec(("[a-z][a-z ]{0,8}[a-z]", proptest::option::of("[a-z0-9.!, =]{0,10}")), 0..6)
        ) {
            let src: Vec<String> = items
                .iter()
                .map(|(k, v)| match v {
                    Some(v) => format!("{k}={{{v}}}"),
                    None => k.clone(),
                })
                .collect();
            let got = kv(&src.join(","));
            let want: Vec<(String, Option<String>)> = items
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            prop_assert_eq!(got, want);
        }
    }
}
