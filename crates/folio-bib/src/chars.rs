//! BibTeX's character classification (bibtex.web §32–§35, with TeX Live's changes:
//! bytes 128–255 are letters and carriage return is white space) and the `cmr10`
//! character widths used by `width$`.

/// Lexical class of a byte (`lex_class`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lex {
    /// Control characters and DEL.
    Illegal,
    /// Space, tab and carriage return.
    White,
    /// `A`–`Z`, `a`–`z` and bytes 128–255.
    Alpha,
    /// `0`–`9`.
    Numeric,
    /// `~` and `-` (name separators).
    Sep,
    /// Everything else.
    Other,
}

const fn build_lex() -> [Lex; 256] {
    let mut t = [Lex::Other; 256];
    let mut i = 128;
    while i < 256 {
        t[i] = Lex::Alpha;
        i += 1;
    }
    let mut i = 0;
    while i < 32 {
        t[i] = Lex::Illegal;
        i += 1;
    }
    t[127] = Lex::Illegal;
    t[b'\t' as usize] = Lex::White;
    t[13] = Lex::White;
    t[b' ' as usize] = Lex::White;
    t[b'~' as usize] = Lex::Sep;
    t[b'-' as usize] = Lex::Sep;
    let mut i = b'0' as usize;
    while i <= b'9' as usize {
        t[i] = Lex::Numeric;
        i += 1;
    }
    let mut i = b'A' as usize;
    while i <= b'Z' as usize {
        t[i] = Lex::Alpha;
        t[i + 32] = Lex::Alpha;
        i += 1;
    }
    t
}

const fn build_id() -> [bool; 256] {
    let mut t = [true; 256];
    let mut i = 0;
    while i < 32 {
        t[i] = false;
        i += 1;
    }
    let bad = b" \t\"#%'(),={}";
    let mut i = 0;
    while i < bad.len() {
        t[bad[i] as usize] = false;
        i += 1;
    }
    t
}

static LEX: [Lex; 256] = build_lex();
static ID: [bool; 256] = build_id();

/// The lexical class of `c`.
#[inline]
pub(crate) fn lex(c: u8) -> Lex {
    LEX[c as usize]
}

/// `lex_class[c] = white_space`.
#[inline]
pub(crate) fn is_white(c: u8) -> bool {
    LEX[c as usize] == Lex::White
}

/// `id_class[c] = legal_id_char`.
#[inline]
pub(crate) fn is_id(c: u8) -> bool {
    ID[c as usize]
}

/// A lower-cased copy.
pub(crate) fn lowered(s: &[u8]) -> Vec<u8> {
    s.to_ascii_lowercase()
}

/// `char_width` (bibtex.web §35): widths of the `cmr10` characters in hundredths of a
/// point; everything outside `' '..='~'` is 0.
static WIDTHS: [u16; 95] = [
    278, 278, 500, 833, 500, 833, 778, 278, 389, 389, 500, 778, 278, 333, 278,
    500, // ' '..'/'
    500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 278, 278, 278, 778, 472,
    472, // '0'..'?'
    778, 750, 708, 722, 764, 681, 653, 785, 750, 361, 514, 778, 625, 917, 750,
    778, // '@'..'O'
    681, 778, 736, 556, 722, 750, 750, 1028, 750, 750, 611, 278, 500, 278, 500,
    278, // 'P'..'_'
    278, 500, 556, 444, 556, 444, 306, 500, 556, 278, 306, 528, 278, 833, 556,
    500, // '`'..'o'
    556, 528, 392, 394, 389, 556, 528, 722, 528, 528, 444, 500, 1000, 500, 500, // 'p'..'~'
];

/// The `width$` width of byte `c`.
#[inline]
pub(crate) fn char_width(c: u8) -> i32 {
    if (b' '..=b'~').contains(&c) {
        i32::from(WIDTHS[(c - b' ') as usize])
    } else {
        0
    }
}

/// Widths of the special characters `\ss`, `\ae`, `\oe`, `\AE`, `\OE`.
pub(crate) const SS_WIDTH: i32 = 500;
pub(crate) const AE_WIDTH: i32 = 722;
pub(crate) const OE_WIDTH: i32 = 778;
pub(crate) const UPPER_AE_WIDTH: i32 = 903;
pub(crate) const UPPER_OE_WIDTH: i32 = 1014;

/// The control sequences that name special characters (`control_seq_ilk`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Special {
    I,
    J,
    Oe,
    OeUpper,
    Ae,
    AeUpper,
    Aa,
    AaUpper,
    O,
    OUpper,
    L,
    LUpper,
    Ss,
}

/// Looks up a control-sequence name (case-sensitive).
pub(crate) fn special(name: &[u8]) -> Option<Special> {
    Some(match name {
        b"i" => Special::I,
        b"j" => Special::J,
        b"oe" => Special::Oe,
        b"OE" => Special::OeUpper,
        b"ae" => Special::Ae,
        b"AE" => Special::AeUpper,
        b"aa" => Special::Aa,
        b"AA" => Special::AaUpper,
        b"o" => Special::O,
        b"O" => Special::OUpper,
        b"l" => Special::L,
        b"L" => Special::LUpper,
        b"ss" => Special::Ss,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC §7.1: width$ uses bibtex.web's cmr10 table
    #[test]
    fn s7_1_width_table_matches_bibtex_web() {
        assert_eq!(char_width(b' '), 278);
        assert_eq!(char_width(b'W'), 1028);
        assert_eq!(char_width(b'|'), 1000);
        assert_eq!(char_width(b'~'), 500);
        assert_eq!(char_width(b'x'), 528);
        assert_eq!(char_width(0xc3), 0);
        assert_eq!(lex(b'~'), Lex::Sep);
        assert_eq!(lex(0xe9), Lex::Alpha);
        assert!(is_white(13));
        assert!(!is_id(b'%'));
        assert!(is_id(b'$'));
    }
}
