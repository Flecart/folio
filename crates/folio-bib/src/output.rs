//! The `.bbl` output buffer with BibTeX's line breaking (bibtex.web §321–§324).
//!
//! `write$` appends to a line buffer; whenever the buffer is longer than
//! `max_print_line` (79) it is broken at the last white space at or before column 79
//! (but not before column 3), and the continuation starts with two spaces. A line
//! without white space up to column 79 breaks at the first white space after it; if
//! there is none the line stays long until more text arrives. `newline$` writes the
//! buffer with trailing white space removed; a buffer of only white space writes
//! nothing, an empty buffer writes an empty line.

use crate::chars::is_white;

const MIN_PRINT_LINE: usize = 3;

#[derive(Debug)]
pub(crate) struct Output {
    buf: Vec<u8>,
    pub text: Vec<u8>,
    max_print_line: usize,
}

impl Output {
    pub fn new(max_print_line: usize) -> Output {
        Output {
            buf: Vec::new(),
            text: Vec::new(),
            max_print_line: max_print_line.max(MIN_PRINT_LINE + 1),
        }
    }

    /// `output_bbl_line`.
    pub fn newline(&mut self) {
        if !self.buf.is_empty() {
            while self.buf.last().is_some_and(|&c| is_white(c)) {
                self.buf.pop();
            }
            if self.buf.is_empty() {
                return;
            }
            self.text.extend_from_slice(&self.buf);
        }
        self.text.push(b'\n');
        self.buf.clear();
    }

    /// `add_out_pool`.
    pub fn write(&mut self, s: &[u8]) {
        self.buf.extend_from_slice(s);
        let max = self.max_print_line;
        let mut unbreakable_tail = false;
        while self.buf.len() > max && !unbreakable_tail {
            let end = self.buf.len();
            let mut p = max;
            let mut found = false;
            while !is_white(self.buf[p]) && p >= MIN_PRINT_LINE {
                p -= 1;
            }
            if p == MIN_PRINT_LINE - 1 {
                // keep: no white space up to max_print_line: break at the first one after it
                p = max + 1;
                while p < end && !is_white(self.buf[p]) {
                    p += 1;
                }
                if p == end {
                    unbreakable_tail = true;
                } else {
                    found = true;
                    while p + 1 < end && is_white(self.buf[p + 1]) {
                        p += 1;
                    }
                }
            } else {
                found = true;
            }
            if found {
                let tail: Vec<u8> = self.buf[p + 1..end].to_vec();
                self.buf.truncate(p);
                self.newline();
                self.buf.extend_from_slice(b"  ");
                self.buf.extend_from_slice(&tail);
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    // SPEC §7.1: .bbl lines are broken as BibTeX breaks them
    #[test]
    fn s7_1_lines_break_at_white_space_before_column_80() {
        let mut o = Output::new(79);
        let word = "abcdefghi ";
        for _ in 0..10 {
            o.write(word.as_bytes());
        }
        o.newline();
        let t = String::from_utf8(o.text).unwrap();
        let lines: Vec<&str> = t.lines().collect();
        assert_eq!(lines[0].len(), 79);
        assert!(lines[1].starts_with("  abcdefghi"));
    }

    #[test]
    fn s7_1_unbreakable_lines_stay_long() {
        let mut o = Output::new(79);
        o.write(&[b'x'; 100]);
        o.write(b" y");
        o.newline();
        let t = String::from_utf8(o.text).unwrap();
        assert_eq!(t, format!("{}\n  y\n", "x".repeat(100)));
    }

    #[test]
    fn s7_1_blank_buffer_writes_nothing() {
        let mut o = Output::new(79);
        o.write(b"   ");
        o.newline();
        o.newline();
        assert_eq!(o.text, b"\n");
    }
}
