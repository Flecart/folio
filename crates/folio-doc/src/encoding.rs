//! Text encoding (SPEC §5.3): Unicode text → glyph codes of an OT1 or T1 font.
//!
//! The source is UTF-8 (§2.1). Each character is mapped to the font encoding of the
//! current font: ASCII is passed through as character codes (TeX's own behaviour, so
//! the TFM ligature programs produce the quotes from two backquotes or two quotes, `--` and `---`), precomposed
//! letters use T1's glyphs, and letters without a glyph are built with TeX's `\accent`
//! (§1123–§1125 of TeX: The Program). Symbols outside both encodings come from TS1
//! (textcomp) or the math symbol fonts, as LaTeX's LICR definitions do.
//!
//! Private-use code points U+F000+c stand for the LICR commands that select a
//! different glyph than the ASCII character in OT1 (`\textless`, `\{`, `\_`, ...).

/// A font encoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Encoding {
    /// Knuth's original 7-bit encoding (Computer Modern).
    OT1,
    /// The Cork 8-bit encoding (EC, cm-super, Latin Modern).
    T1,
}

/// How to typeset one character.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyphs {
    /// A character code of the current font.
    Code(u16),
    /// An accent (code in the current font) over a base character.
    Accent {
        /// Accent character code.
        accent: u16,
        /// Base character (to be encoded itself).
        base: char,
    },
    /// A cedilla or ogonek (below the base): typeset as accent with the base.
    Below {
        /// Accent character code.
        accent: u16,
        /// Base character.
        base: char,
    },
    /// A character of the TS1 (textcomp) font of the current family.
    Ts1(u16),
    /// A character of a math symbol font.
    Symbol(&'static str, u16),
    /// Several characters (e.g. `…` as three periods with kerns).
    Ellipsis,
    /// No glyph.
    Missing,
}

/// The private-use stand-in for an LICR symbol command.
pub const fn licr(c: char) -> char {
    match char::from_u32(0xF000 + c as u32) {
        Some(p) => p,
        None => c,
    }
}

fn decompose(c: char) -> Option<(char, char)> {
    // base + combining mark; the inverse of build::compose for the letters it knows,
    // plus a few more
    let t: &[(char, char, char)] = &[
        ('à', 'a', '\u{300}'),
        ('è', 'e', '\u{300}'),
        ('ì', 'ı', '\u{300}'),
        ('ò', 'o', '\u{300}'),
        ('ù', 'u', '\u{300}'),
        ('À', 'A', '\u{300}'),
        ('È', 'E', '\u{300}'),
        ('Ì', 'I', '\u{300}'),
        ('Ò', 'O', '\u{300}'),
        ('Ù', 'U', '\u{300}'),
        ('á', 'a', '\u{301}'),
        ('é', 'e', '\u{301}'),
        ('í', 'ı', '\u{301}'),
        ('ó', 'o', '\u{301}'),
        ('ú', 'u', '\u{301}'),
        ('ý', 'y', '\u{301}'),
        ('ć', 'c', '\u{301}'),
        ('ń', 'n', '\u{301}'),
        ('ś', 's', '\u{301}'),
        ('ź', 'z', '\u{301}'),
        ('Á', 'A', '\u{301}'),
        ('É', 'E', '\u{301}'),
        ('Í', 'I', '\u{301}'),
        ('Ó', 'O', '\u{301}'),
        ('Ú', 'U', '\u{301}'),
        ('Ý', 'Y', '\u{301}'),
        ('â', 'a', '\u{302}'),
        ('ê', 'e', '\u{302}'),
        ('î', 'ı', '\u{302}'),
        ('ô', 'o', '\u{302}'),
        ('û', 'u', '\u{302}'),
        ('Â', 'A', '\u{302}'),
        ('Ê', 'E', '\u{302}'),
        ('Î', 'I', '\u{302}'),
        ('Ô', 'O', '\u{302}'),
        ('Û', 'U', '\u{302}'),
        ('ã', 'a', '\u{303}'),
        ('õ', 'o', '\u{303}'),
        ('ñ', 'n', '\u{303}'),
        ('Ã', 'A', '\u{303}'),
        ('Õ', 'O', '\u{303}'),
        ('Ñ', 'N', '\u{303}'),
        ('ä', 'a', '\u{308}'),
        ('ë', 'e', '\u{308}'),
        ('ï', 'ı', '\u{308}'),
        ('ö', 'o', '\u{308}'),
        ('ü', 'u', '\u{308}'),
        ('ÿ', 'y', '\u{308}'),
        ('Ä', 'A', '\u{308}'),
        ('Ë', 'E', '\u{308}'),
        ('Ï', 'I', '\u{308}'),
        ('Ö', 'O', '\u{308}'),
        ('Ü', 'U', '\u{308}'),
        ('Ÿ', 'Y', '\u{308}'),
        ('ç', 'c', '\u{327}'),
        ('Ç', 'C', '\u{327}'),
        ('ş', 's', '\u{327}'),
        ('å', 'a', '\u{30a}'),
        ('Å', 'A', '\u{30a}'),
        ('ů', 'u', '\u{30a}'),
        ('č', 'c', '\u{30c}'),
        ('š', 's', '\u{30c}'),
        ('ž', 'z', '\u{30c}'),
        ('ř', 'r', '\u{30c}'),
        ('ě', 'e', '\u{30c}'),
        ('ň', 'n', '\u{30c}'),
        ('Č', 'C', '\u{30c}'),
        ('Š', 'S', '\u{30c}'),
        ('Ž', 'Z', '\u{30c}'),
        ('Ř', 'R', '\u{30c}'),
        ('Ě', 'E', '\u{30c}'),
        ('ő', 'o', '\u{30b}'),
        ('ű', 'u', '\u{30b}'),
        ('ą', 'a', '\u{328}'),
        ('ę', 'e', '\u{328}'),
        ('ă', 'a', '\u{306}'),
        ('ğ', 'g', '\u{306}'),
        ('ż', 'z', '\u{307}'),
        ('ā', 'a', '\u{304}'),
        ('ē', 'e', '\u{304}'),
        ('ō', 'o', '\u{304}'),
    ];
    t.iter().find(|x| x.0 == c).map(|x| (x.1, x.2))
}

fn ot1_accent(m: char) -> Option<u16> {
    Some(match m {
        '\u{300}' => 18,
        '\u{301}' => 19,
        '\u{30c}' => 20,
        '\u{306}' => 21,
        '\u{304}' => 22,
        '\u{30a}' => 23,
        '\u{327}' => 24,
        '\u{302}' => 94,
        '\u{303}' => 126,
        '\u{308}' => 127,
        '\u{30b}' => 125,
        '\u{307}' => 95,
        _ => return None,
    })
}

fn t1_accent(m: char) -> Option<u16> {
    Some(match m {
        '\u{300}' => 0,
        '\u{301}' => 1,
        '\u{302}' => 2,
        '\u{303}' => 3,
        '\u{308}' => 4,
        '\u{30b}' => 5,
        '\u{30a}' => 6,
        '\u{30c}' => 7,
        '\u{306}' => 8,
        '\u{304}' => 9,
        '\u{307}' => 10,
        '\u{327}' => 11,
        '\u{328}' => 12,
        _ => return None,
    })
}

/// The accent code for a combining mark in `enc`.
pub fn accent_code(enc: Encoding, m: char) -> Option<u16> {
    match enc {
        Encoding::OT1 => ot1_accent(m),
        Encoding::T1 => t1_accent(m),
    }
}

fn ts1(c: char) -> Option<u16> {
    Some(match c {
        '€' => 191,
        '°' => 176,
        '℃' => 137,
        'µ' => 181,
        '™' => 151,
        '½' => 189,
        '¼' => 188,
        '¾' => 190,
        '•' => 136,
        '©' => 169,
        '®' => 174,
        '±' => 177,
        '×' => 214,
        '÷' => 246,
        '¢' => 162,
        '¥' => 165,
        '‰' => 135,
        '†' => 132,
        '‡' => 133,
        '¶' => 182,
        '¹' => 185,
        '²' => 178,
        '³' => 179,
        'ª' => 170,
        'º' => 186,
        '·' => 183,
        '◯' => 79,
        '″' => 148,
        '′' => 147,
        '∗' => 42,
        _ => return None,
    })
}

fn t1_upper(c: char) -> Option<u16> {
    Some(match c {
        'Ă' => 0x80,
        'Ą' => 0x81,
        'Ć' => 0x82,
        'Č' => 0x83,
        'Ď' => 0x84,
        'Ě' => 0x85,
        'Ę' => 0x86,
        'Ğ' => 0x87,
        'Ĺ' => 0x88,
        'Ľ' => 0x89,
        'Ł' => 0x8A,
        'Ń' => 0x8B,
        'Ň' => 0x8C,
        'Ŋ' => 0x8D,
        'Ő' => 0x8E,
        'Ŕ' => 0x8F,
        'Ř' => 0x90,
        'Ś' => 0x91,
        'Š' => 0x92,
        'Ş' => 0x93,
        'Ť' => 0x94,
        'Ţ' => 0x95,
        'Ű' => 0x96,
        'Ů' => 0x97,
        'Ÿ' => 0x98,
        'Ź' => 0x99,
        'Ž' => 0x9A,
        'Ż' => 0x9B,
        'Ĳ' => 0x9C,
        'İ' => 0x9D,
        'đ' => 0x9E,
        '§' => 0x9F,
        'ă' => 0xA0,
        'ą' => 0xA1,
        'ć' => 0xA2,
        'č' => 0xA3,
        'ď' => 0xA4,
        'ě' => 0xA5,
        'ę' => 0xA6,
        'ğ' => 0xA7,
        'ĺ' => 0xA8,
        'ľ' => 0xA9,
        'ł' => 0xAA,
        'ń' => 0xAB,
        'ň' => 0xAC,
        'ŋ' => 0xAD,
        'ő' => 0xAE,
        'ŕ' => 0xAF,
        'ř' => 0xB0,
        'ś' => 0xB1,
        'š' => 0xB2,
        'ş' => 0xB3,
        'ť' => 0xB4,
        'ţ' => 0xB5,
        'ű' => 0xB6,
        'ů' => 0xB7,
        'ÿ' => 0xB8,
        'ź' => 0xB9,
        'ž' => 0xBA,
        'ż' => 0xBB,
        'ĳ' => 0xBC,
        '¡' => 0xBD,
        '¿' => 0xBE,
        '£' => 0xBF,
        'Œ' => 0xD7,
        'œ' => 0xF7,
        'ß' => 0xFF,
        'Đ' => 0xD0,
        '‘' => 96,
        '’' => 39,
        '“' => 16,
        '”' => 17,
        '„' => 18,
        '‚' => 13,
        '‹' => 14,
        '›' => 15,
        '«' => 19,
        '»' => 20,
        '–' => 21,
        '—' => 22,
        'ı' => 25,
        'ȷ' => 26,
        '␣' => 32,
        _ => {
            let u = c as u32;
            if (0xC0..=0xFE).contains(&u) && u != 0xD7 && u != 0xF7 && u != 0xDF {
                return Some(u as u16);
            }
            return None;
        }
    })
}

/// The private-use stand-in for `\ding{n}` (pifont): character `n` of the Zapf
/// Dingbats font `U/pzd/m/n` (SPEC §5.3).
pub fn ding(n: u8) -> char {
    char::from_u32(0xF100 + u32::from(n)).unwrap_or('\u{F100}')
}

/// The private-use stand-in for `\char n` / `\symbol{n}`: slot `n` of the current
/// font, whatever its encoding (SPEC §5.3).
pub fn raw_slot(n: u32) -> char {
    char::from_u32(0xF200 + n.min(255)).unwrap_or('\u{F200}')
}

/// Maps a character to glyphs in `enc` (SPEC §5.3).
pub fn encode(c: char, enc: Encoding) -> Glyphs {
    let u = c as u32;
    // \char stand-ins
    if (0xF200..0xF300).contains(&u) {
        return Glyphs::Code((u - 0xF200) as u16);
    }
    // \ding stand-ins
    if (0xF100..0xF200).contains(&u) {
        return Glyphs::Symbol("pzd", (u - 0xF100) as u16);
    }
    // LICR stand-ins
    if (0xF000..0xF080).contains(&u) {
        let a = (u - 0xF000) as u16;
        return match enc {
            Encoding::T1 => Glyphs::Code(a),
            Encoding::OT1 => match a {
                60 => Glyphs::Symbol("cmmi", 60),
                62 => Glyphs::Symbol("cmmi", 62),
                124 => Glyphs::Symbol("cmsy", 106),
                92 => Glyphs::Symbol("cmsy", 110),
                123 => Glyphs::Symbol("cmsy", 102),
                125 => Glyphs::Symbol("cmsy", 103),
                95 => Glyphs::Code(95), // drawn as a rule by the typesetter
                126 => Glyphs::Code(126),
                94 => Glyphs::Code(94),
                _ => Glyphs::Code(a),
            },
        };
    }
    if (32..127).contains(&u) {
        return Glyphs::Code(u as u16);
    }
    if c == '…' {
        return Glyphs::Ellipsis;
    }
    match enc {
        Encoding::T1 => {
            if let Some(g) = t1_upper(c) {
                return Glyphs::Code(g);
            }
        }
        Encoding::OT1 => {
            let g = match c {
                '‘' => Some(96),
                '’' => Some(39),
                '“' => Some(92),
                '”' => Some(34),
                '–' => Some(123),
                '—' => Some(124),
                'ß' => Some(25),
                'æ' => Some(26),
                'œ' => Some(27),
                'ø' => Some(28),
                'Æ' => Some(29),
                'Œ' => Some(30),
                'Ø' => Some(31),
                'ı' => Some(16),
                'ȷ' => Some(17),
                '¡' => Some(60),
                '¿' => Some(62),
                _ => None,
            };
            if let Some(g) = g {
                return Glyphs::Code(g);
            }
            match c {
                '§' => return Glyphs::Symbol("cmsy", 120),
                '¶' => return Glyphs::Symbol("cmsy", 123),
                '†' => return Glyphs::Symbol("cmsy", 121),
                '‡' => return Glyphs::Symbol("cmsy", 122),
                '•' => return Glyphs::Symbol("cmsy", 15),
                'ł' | 'Ł' => {
                    return Glyphs::Accent {
                        accent: 32,
                        base: if c == 'ł' { 'l' } else { 'L' },
                    }
                }
                _ => {}
            }
        }
    }
    if let Some((base, mark)) = decompose(c) {
        let code = accent_code(enc, mark);
        if let Some(code) = code {
            if matches!(mark, '\u{327}' | '\u{328}') {
                return Glyphs::Below { accent: code, base };
            }
            return Glyphs::Accent { accent: code, base };
        }
    }
    if let Some(t) = ts1(c) {
        return Glyphs::Ts1(t);
    }
    match c {
        '−' => Glyphs::Symbol("cmsy", 0),
        '∗' => Glyphs::Symbol("cmsy", 3),
        '⋆' => Glyphs::Symbol("cmmi", 63),
        '\u{a0}' => Glyphs::Code(32),
        _ => Glyphs::Missing,
    }
}

/// The lowercase table of an encoding for hyphenation: `(code, letter, uppercase)`.
pub fn lc_entries(enc: Encoding) -> Vec<(u8, char, bool)> {
    let mut v = Vec::new();
    if enc == Encoding::T1 {
        for u in 0x80u32..=0xFF {
            let c = (0xC0..=0xFF)
                .contains(&u)
                .then(|| char::from_u32(u))
                .flatten();
            let ch = match u {
                0xD7 => Some('œ'),
                0xF7 => Some('œ'),
                0xFF => Some('ß'),
                0xDF => Some('s'),
                _ => c,
            };
            let ch = ch.or_else(|| {
                // reverse lookup in the 0x80–0xBF block
                (0x0100u32..0x0180)
                    .filter_map(char::from_u32)
                    .find(|&x| t1_upper(x) == Some(u as u16))
            });
            if let Some(ch) = ch {
                if ch.is_alphabetic() {
                    let lower = ch.to_lowercase().next().unwrap_or(ch);
                    v.push((u as u8, lower, ch.is_uppercase()));
                }
            }
        }
    } else {
        for (code, ch) in [(25u8, 'ß'), (26, 'æ'), (27, 'œ'), (28, 'ø')] {
            v.push((code, ch, false));
        }
        for (code, ch) in [(29u8, 'æ'), (30, 'œ'), (31, 'ø')] {
            v.push((code, ch, true));
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s5_3_t1_precomposed_and_ot1_accents() {
        assert_eq!(encode('é', Encoding::T1), Glyphs::Code(0xE9));
        assert_eq!(encode('ß', Encoding::T1), Glyphs::Code(0xFF));
        assert_eq!(encode('Ł', Encoding::T1), Glyphs::Code(0x8A));
        assert_eq!(
            encode('é', Encoding::OT1),
            Glyphs::Accent {
                accent: 19,
                base: 'e'
            }
        );
        assert_eq!(encode('“', Encoding::OT1), Glyphs::Code(92));
        assert_eq!(encode('“', Encoding::T1), Glyphs::Code(16));
        assert_eq!(encode('€', Encoding::T1), Glyphs::Ts1(191));
        assert_eq!(encode(licr('<'), Encoding::OT1), Glyphs::Symbol("cmmi", 60));
        assert_eq!(encode(licr('<'), Encoding::T1), Glyphs::Code(60));
        assert_eq!(encode(ding(51), Encoding::T1), Glyphs::Symbol("pzd", 51));
    }

    #[test]
    fn s5_3_t1_lccodes_cover_umlauts() {
        let lc = lc_entries(Encoding::T1);
        assert!(lc.contains(&(0xFC, 'ü', false)));
        assert!(lc.contains(&(0xDC, 'ü', true)));
    }
}
