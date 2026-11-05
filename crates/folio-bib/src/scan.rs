//! BibTeX's line-oriented input scanner (bibtex.web §47, §75–§88).
//!
//! BibTeX reads its `.bst` and `.bib` files one line at a time into a buffer
//! (removing trailing white space, `input_ln`) and scans that buffer with two
//! pointers. Reproducing this model exactly is what makes error recovery and
//! white-space handling identical to `bibtex`, so the `.bib` parser and the
//! `.bst` reader are both written on top of it.

use crate::chars::{is_id, is_white, lex, Lex};

/// Result of [`Scanner::scan_identifier`] (`scan_result`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IdResult {
    /// No identifier characters.
    Null,
    /// Stopped at one of the specified characters.
    SpecifiedCharAdjacent,
    /// Stopped at some other illegal identifier character.
    OtherCharAdjacent,
    /// Stopped at white space or the end of the line.
    WhiteAdjacent,
}

/// The current line plus the scanning pointers.
#[derive(Debug)]
pub(crate) struct Scanner<'a> {
    src: &'a [u8],
    /// Offset of the next unread line in `src`.
    next: usize,
    /// The current line (trailing white space removed).
    pub buf: Vec<u8>,
    /// Offset of `buf[0]` in `src`.
    pub line_start: usize,
    /// 1-based number of the current line (0 before the first).
    pub line: usize,
    /// Start of the current token (`buf_ptr1`).
    pub p1: usize,
    /// Scanning position (`buf_ptr2`).
    pub p2: usize,
}

impl<'a> Scanner<'a> {
    pub fn new(src: &'a [u8]) -> Scanner<'a> {
        Scanner {
            src,
            next: 0,
            buf: Vec::new(),
            line_start: 0,
            line: 0,
            p1: 0,
            p2: 0,
        }
    }

    /// A scanner whose current line is the one starting at `line_start` (line number
    /// `line`).
    pub fn resume(src: &'a [u8], line_start: usize, line: usize) -> Scanner<'a> {
        let mut s = Scanner::new(src);
        s.next = line_start.min(src.len());
        s.line = line.saturating_sub(1);
        s.input_ln();
        s
    }

    /// `last`: the length of the current line.
    #[inline]
    pub fn last(&self) -> usize {
        self.buf.len()
    }

    /// `eof(f)`: every line has been read.
    pub fn eof(&self) -> bool {
        self.next >= self.src.len()
    }

    /// `input_ln`: reads the next line into the buffer. Returns `false` at the end of
    /// the file (and empties the buffer).
    pub fn input_ln(&mut self) -> bool {
        self.buf.clear();
        if self.eof() {
            self.line_start = self.src.len();
            return false;
        }
        let rest = &self.src[self.next..];
        let len = rest.iter().position(|&c| c == b'\n').unwrap_or(rest.len());
        let mut end = len;
        while end > 0 && is_white(rest[end - 1]) {
            end -= 1;
        }
        self.buf.extend_from_slice(&rest[..end]);
        self.line_start = self.next;
        self.next += (len + 1).min(rest.len());
        self.line += 1;
        true
    }

    /// `scan_char`: the byte at the scanning position (0 past the end of the line).
    #[inline]
    pub fn ch(&self) -> u8 {
        self.buf.get(self.p2).copied().unwrap_or(0)
    }

    /// `buf_ptr2 < last`.
    #[inline]
    pub fn more(&self) -> bool {
        self.p2 < self.buf.len()
    }

    /// The current token `buf[p1..p2]`.
    pub fn token(&self) -> &[u8] {
        &self.buf[self.p1..self.p2]
    }

    /// Source offset of buffer position `p`.
    pub fn offset(&self, p: usize) -> usize {
        self.line_start + p
    }

    fn scan_while(&mut self, f: impl Fn(u8) -> bool) -> bool {
        self.p1 = self.p2;
        while self.more() && f(self.ch()) {
            self.p2 += 1;
        }
        self.more()
    }

    /// `scan1`: up to `c` or the end of the line.
    pub fn scan1(&mut self, c: u8) -> bool {
        self.scan_while(|x| x != c)
    }

    /// `scan1_white`: up to `c`, white space or the end of the line.
    pub fn scan1_white(&mut self, c: u8) -> bool {
        self.scan_while(|x| x != c && !is_white(x))
    }

    /// `scan2_white`: up to `a`, `b`, white space or the end of the line.
    pub fn scan2_white(&mut self, a: u8, b: u8) -> bool {
        self.scan_while(|x| x != a && x != b && !is_white(x))
    }

    /// `scan_alpha`: letters; `true` if there was at least one.
    pub fn scan_alpha(&mut self) -> bool {
        self.scan_while(|x| lex(x) == Lex::Alpha);
        self.p2 > self.p1
    }

    /// `scan_identifier`.
    pub fn scan_identifier(&mut self, a: u8, b: u8, c: u8) -> IdResult {
        self.p1 = self.p2;
        if lex(self.ch()) != Lex::Numeric {
            while self.more() && is_id(self.ch()) {
                self.p2 += 1;
            }
        }
        if self.p2 == self.p1 {
            IdResult::Null
        } else if is_white(self.ch()) || !self.more() {
            IdResult::WhiteAdjacent
        } else if self.ch() == a || self.ch() == b || self.ch() == c {
            IdResult::SpecifiedCharAdjacent
        } else {
            IdResult::OtherCharAdjacent
        }
    }

    /// `scan_nonneg_integer`: digits; `true` if there was at least one.
    pub fn scan_nonneg_integer(&mut self) -> bool {
        self.scan_while(|x| lex(x) == Lex::Numeric);
        self.p2 > self.p1
    }

    /// `scan_integer`: an optional `-` and digits. Returns the value (wrapping like a
    /// 32-bit Pascal integer) if there was at least one digit.
    pub fn scan_integer(&mut self) -> Option<i32> {
        self.p1 = self.p2;
        let neg = self.ch() == b'-';
        if neg {
            self.p2 += 1;
        }
        let digits_start = self.p2;
        let mut v: i32 = 0;
        while self.more() && lex(self.ch()) == Lex::Numeric {
            v = v.wrapping_mul(10).wrapping_add(i32::from(self.ch() - b'0'));
            self.p2 += 1;
        }
        if self.p2 == digits_start {
            return None;
        }
        Some(if neg { v.wrapping_neg() } else { v })
    }

    /// `scan_white_space`: skips white space; `true` if a non-white byte follows on
    /// this line.
    pub fn scan_white_space(&mut self) -> bool {
        while self.more() && is_white(self.ch()) {
            self.p2 += 1;
        }
        self.more()
    }

    /// The current line split at the scanning position, as BibTeX prints it after an
    /// error (`print_bad_input_line`), without the leading ` : `.
    pub fn bad_line(&self) -> (String, String) {
        let show = |s: &[u8]| -> String {
            let v: Vec<u8> = s
                .iter()
                .map(|&c| if is_white(c) { b' ' } else { c })
                .collect();
            String::from_utf8_lossy(&v).into_owned()
        };
        let p = self.p2.min(self.buf.len());
        (show(&self.buf[..p]), show(&self.buf[p..]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC §7.1: input lines lose trailing white space, as in bibtex's input_ln
    #[test]
    fn s7_1_input_ln_strips_trailing_white() {
        let mut s = Scanner::new(b"ab \t\r\n\ncd");
        assert!(s.input_ln());
        assert_eq!(s.buf, b"ab");
        assert!(s.input_ln());
        assert_eq!(s.buf, b"");
        assert!(s.input_ln());
        assert_eq!(s.buf, b"cd");
        assert!(s.eof());
        assert!(!s.input_ln());
    }

    #[test]
    fn s7_1_scan_identifier_results() {
        let mut s = Scanner::new(b"abc=1 def 9x");
        s.input_ln();
        assert_eq!(
            s.scan_identifier(b'=', b'=', b'='),
            IdResult::SpecifiedCharAdjacent
        );
        assert_eq!(s.token(), b"abc");
        s.p2 = 6;
        assert_eq!(s.scan_identifier(b'=', b'=', b'='), IdResult::WhiteAdjacent);
        s.p2 = 10;
        assert_eq!(s.scan_identifier(b'=', b'=', b'='), IdResult::Null);
    }
}
