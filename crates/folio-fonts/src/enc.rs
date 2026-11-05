//! PostScript encoding vectors (`.enc` files; SPEC §8.2): `/Name [ /glyph0 ... ] def`,
//! with `%` comments, as dvips and pdfTeX read them.

/// An encoding: up to 256 glyph names, by character code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Encoding {
    /// The encoding's name (the PostScript name before the array).
    pub name: String,
    /// Glyph name per code (`None` past the end of the vector).
    pub glyphs: Vec<Option<String>>,
}

impl Encoding {
    /// The glyph name of `code` (`.notdef` counts as none).
    pub fn glyph(&self, code: u8) -> Option<&str> {
        self.glyphs
            .get(usize::from(code))
            .and_then(Option::as_deref)
            .filter(|g| *g != ".notdef")
    }
}

/// Parses an encoding file. `None` if it has no `[ ... ]` vector.
pub fn parse(text: &str) -> Option<Encoding> {
    let mut clean = String::with_capacity(text.len());
    for line in text.lines() {
        let l = line.split('%').next().unwrap_or("");
        clean.push_str(l);
        clean.push('\n');
    }
    let open = clean.find('[')?;
    let close = open + clean[open..].find(']')?;
    let name = clean[..open]
        .split_whitespace()
        .last()
        .map(|n| n.trim_start_matches('/').to_string())
        .unwrap_or_default();
    let glyphs: Vec<Option<String>> = clean[open + 1..close]
        .split(|c: char| c.is_whitespace() || c == '/')
        .filter(|t| !t.is_empty())
        .take(256)
        .map(|t| Some(t.to_string()))
        .collect();
    Some(Encoding { name, glyphs })
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC §8.2: .enc files.
    #[test]
    fn s8_2_encoding_vectors() {
        let e = parse(
            "% comment [ /no ]\n/TeXBase1Encoding [\n/.notdef/dotaccent /fi % x\n/fl\n] def\n",
        )
        .expect("vector");
        assert_eq!(e.name, "TeXBase1Encoding");
        assert_eq!(e.glyph(0), None);
        assert_eq!(e.glyph(1), Some("dotaccent"));
        assert_eq!(e.glyph(3), Some("fl"));
        assert_eq!(e.glyph(4), None);
    }
}
