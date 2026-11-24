//! The `.bib` database parser (bibtex.web §223–§273).
//!
//! [`BibFile::parse`] turns a database into a list of [`Item`]s (entries, `@string`
//! definitions and `@preamble`s) with source spans. The scanner is a port of BibTeX's,
//! so everything that decides *what text* a field holds is identical:
//!
//! - text outside entries is ignored, up to the next `@` (comments need no syntax);
//! - `@comment` is skipped *without* reading its braces (as in BibTeX, so an `@entry`
//!   inside a comment is still read);
//! - entries and commands are delimited by `{..}` or `(..)`;
//! - a field value is a `#`-concatenation of `{..}`/`".."` strings (brace-balanced),
//!   numbers and macro names; runs of white space (including line ends) become one
//!   space;
//! - on a syntax error BibTeX reports it and resumes scanning for the next `@` at the
//!   error position. The parts read before the error are kept: an entry keeps the
//!   fields that were complete, a `@string` whose value failed defines the macro as its
//!   own name. [`Entry::complete`] tells whether an entry ended normally.
//!
//! What depends on the style (which fields are stored, which entries are cited, macro
//! values) is decided later, when the interpreter replays the items in order.
//!
//! The parser never panics on any input.

use crate::chars::{lex, lowered, Lex};
use crate::message::{codes, Message, Severity};
use crate::scan::{IdResult, Scanner};
use std::ops::Range;

/// A parsed `.bib` file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BibFile {
    /// The file name, used in messages (for example `refs.bib`).
    pub name: String,
    /// The entries and commands, in file order.
    pub items: Vec<Item>,
    /// Syntax errors, in order.
    pub messages: Vec<Message>,
    /// The source, kept for re-scanning after a repeated entry.
    pub(crate) source: Source,
}

/// The raw bytes of a database (shared; `Debug` shows only the length).
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct Source(pub std::sync::Arc<[u8]>);

impl std::fmt::Debug for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "<{} bytes>", self.0.len())
    }
}

/// A scanner position: right after an entry's database key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Resume {
    pub line_start: usize,
    pub line: usize,
    pub p2: usize,
}

/// One database item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    /// `@type{key, field = value, ...}`.
    Entry(Entry),
    /// `@string{name = value}`.
    String(StringDef),
    /// `@preamble{value}`.
    Preamble(Preamble),
}

/// A database entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The entry type as written (`article`, `Book`, ...); BibTeX ignores its case.
    pub entry_type: Vec<u8>,
    /// The database key as written, or `None` if an error came before it.
    pub key: Option<Vec<u8>>,
    /// Line of the key (BibTeX's warnings about the entry point there).
    pub key_line: usize,
    /// The fields that were read completely, in order.
    pub fields: Vec<Field>,
    /// `false` if a syntax error ended the entry early.
    pub complete: bool,
    /// Byte range from `@` to the end of what was read.
    pub span: Range<usize>,
    /// Where BibTeX resumes scanning if this entry turns out to repeat an earlier key.
    pub(crate) resume: Resume,
}

/// One `name = value` field of an entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    /// The field name as written; BibTeX ignores its case.
    pub name: Vec<u8>,
    /// The value.
    pub value: Value,
    /// Byte range of `name = value`.
    pub span: Range<usize>,
    /// The line where the value ended (BibTeX's warnings about it point there).
    pub line: usize,
}

/// A field value: the `#`-separated parts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Value {
    /// The parts, in order.
    pub parts: Vec<Part>,
}

/// One part of a [`Value`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    /// A `{..}` or `".."` string without its delimiters. White space is already
    /// compressed: every run became one space (a run right after the opening delimiter
    /// gives a leading space).
    Text {
        /// The text.
        text: Vec<u8>,
        /// Byte range including the delimiters.
        span: Range<usize>,
    },
    /// A nonnegative number.
    Number {
        /// The digits.
        text: Vec<u8>,
        /// Byte range.
        span: Range<usize>,
    },
    /// A macro (`@string` or `.bst` `MACRO`) name as written; case is ignored.
    Macro {
        /// The name.
        name: Vec<u8>,
        /// Byte range.
        span: Range<usize>,
        /// Line of the name.
        line: usize,
    },
}

/// `@string{name = value}`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StringDef {
    /// The macro name as written; case is ignored.
    pub name: Vec<u8>,
    /// The value, or `None` if a syntax error came first (BibTeX then defines the macro
    /// as its own name).
    pub value: Option<Value>,
    /// Line of the end of the definition.
    pub line: usize,
    /// Byte range.
    pub span: Range<usize>,
}

/// `@preamble{value}`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preamble {
    /// The value.
    pub value: Value,
    /// Line of the end of the value.
    pub line: usize,
    /// Byte range.
    pub span: Range<usize>,
}

impl BibFile {
    /// Parses `src` (the contents of file `name`). Never panics.
    pub fn parse(name: &str, src: &str) -> BibFile {
        BibFile::parse_bytes(name, src.as_bytes())
    }

    /// Parses raw bytes. BibTeX is byte-oriented; this keeps non-UTF-8 (for example
    /// Latin-1) databases byte-exact.
    pub fn parse_bytes(name: &str, src: &[u8]) -> BibFile {
        let source = Source(std::sync::Arc::from(src));
        let mut p = Parser {
            s: Scanner::new(src),
            name,
            items: Vec::new(),
            messages: Vec::new(),
            at_command: false,
            right_outer: b'}',
        };
        while !p.s.eof() {
            p.command_or_entry();
        }
        BibFile {
            name: name.to_owned(),
            items: p.items,
            messages: p.messages,
            source,
        }
    }

    /// The items BibTeX reads when it abandons an entry at `r` (a repeated entry):
    /// scanning restarts right after that entry's key, so an `@` inside the rest of
    /// the entry begins a new item.
    pub(crate) fn reparse_from(&self, r: Resume) -> (Vec<Item>, Vec<Message>) {
        let src: &[u8] = &self.source.0;
        let mut p = Parser {
            s: Scanner::resume(src, r.line_start, r.line),
            name: &self.name,
            items: Vec::new(),
            messages: Vec::new(),
            at_command: false,
            right_outer: b'}',
        };
        p.s.p2 = r.p2.min(p.s.last());
        while !p.s.eof() {
            p.command_or_entry();
        }
        (p.items, p.messages)
    }

    /// The entries, in file order.
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.items.iter().filter_map(|i| match i {
            Item::Entry(e) => Some(e),
            _ => None,
        })
    }
}

impl Entry {
    /// The first field called `name` (case-insensitive).
    pub fn field(&self, name: &str) -> Option<&Field> {
        self.fields
            .iter()
            .find(|f| f.name.eq_ignore_ascii_case(name.as_bytes()))
    }

    /// The key as text (invalid UTF-8 replaced).
    pub fn key_str(&self) -> Option<std::borrow::Cow<'_, str>> {
        self.key.as_deref().map(String::from_utf8_lossy)
    }
}

/// A syntax error was reported; the current item is abandoned.
struct Abort;

struct Parser<'a> {
    s: Scanner<'a>,
    name: &'a str,
    items: Vec<Item>,
    messages: Vec<Message>,
    at_command: bool,
    right_outer: u8,
}

impl Parser<'_> {
    /// `bib_err`: reports a syntax error at the scanning position.
    fn err(&mut self, text: &str) -> Abort {
        let (before, after) = self.s.bad_line();
        let what = if self.at_command { "command" } else { "entry" };
        let pos = self.s.offset(self.s.p2.min(self.s.last()));
        self.messages.push(
            Message::new(
                Severity::Error,
                codes::BIB_SYNTAX,
                format!("{text} : {before} : {after} I'm skipping whatever remains of this {what}"),
            )
            .at(self.name, self.s.line, Some(pos..pos)),
        );
        Abort
    }

    /// `eat_bib_white_space`: skips white space and line ends; `false` at the end of the
    /// file.
    fn eat_white(&mut self) -> bool {
        while !self.s.scan_white_space() {
            if !self.s.input_ln() {
                return false;
            }
            self.s.p2 = 0;
        }
        true
    }

    /// `eat_bib_white_and_eof_check`.
    fn eat_white_or_err(&mut self) -> Result<(), Abort> {
        if self.eat_white() {
            Ok(())
        } else {
            Err(self.err("Illegal end of database file"))
        }
    }

    fn id_check(&mut self, r: IdResult, what: &str) -> Result<(), Abort> {
        match r {
            IdResult::WhiteAdjacent | IdResult::SpecifiedCharAdjacent => Ok(()),
            IdResult::Null => Err(self.err(&format!("You're missing {what}"))),
            IdResult::OtherCharAdjacent => {
                let c = char::from(self.s.ch());
                Err(self.err(&format!("\"{c}\" immediately follows {what}")))
            }
        }
    }

    fn open_delim(&mut self) -> Result<(), Abort> {
        match self.s.ch() {
            b'{' => self.right_outer = b'}',
            b'(' => self.right_outer = b')',
            _ => return Err(self.err("I was expecting a `{' or a `('")),
        }
        self.s.p2 += 1;
        Ok(())
    }

    fn here(&self) -> usize {
        self.s.offset(self.s.p2.min(self.s.last()))
    }

    /// `get_bib_command_or_entry_and_process`.
    fn command_or_entry(&mut self) {
        self.at_command = false;
        while !self.s.scan1(b'@') {
            if !self.s.input_ln() {
                return;
            }
            self.s.p2 = 0;
        }
        let start = self.here();
        self.s.p2 += 1;
        let _ = self.item(start);
    }

    fn item(&mut self, start: usize) -> Result<(), Abort> {
        self.eat_white_or_err()?;
        let r = self.s.scan_identifier(b'{', b'(', b'(');
        self.id_check(r, "an entry type")?;
        let ty = self.s.token().to_vec();
        match lowered(&ty).as_slice() {
            b"comment" => {
                // keep: flushed: everything up to the next `@` is ignored anyway
                self.at_command = true;
                Ok(())
            }
            b"preamble" => {
                self.at_command = true;
                self.eat_white_or_err()?;
                self.open_delim()?;
                self.eat_white_or_err()?;
                let value = self.value()?;
                self.items.push(Item::Preamble(Preamble {
                    value,
                    line: self.s.line,
                    span: start..self.here(),
                }));
                if self.s.ch() != self.right_outer {
                    let c = char::from(self.right_outer);
                    return Err(self.err(&format!("Missing \"{c}\" in preamble command")));
                }
                self.s.p2 += 1;
                Ok(())
            }
            b"string" => {
                self.at_command = true;
                self.eat_white_or_err()?;
                self.open_delim()?;
                self.eat_white_or_err()?;
                let r = self.s.scan_identifier(b'=', b'=', b'=');
                self.id_check(r, "a string name")?;
                let name = self.s.token().to_vec();
                // keep: the macro exists from here on (defined as its own name on error)
                let idx = self.items.len();
                self.items.push(Item::String(StringDef {
                    name,
                    value: None,
                    line: self.s.line,
                    span: start..self.here(),
                }));
                self.eat_white_or_err()?;
                if self.s.ch() != b'=' {
                    return Err(self.err("I was expecting an \"=\""));
                }
                self.s.p2 += 1;
                self.eat_white_or_err()?;
                let value = self.value()?;
                let (line, end) = (self.s.line, self.here());
                if let Some(Item::String(d)) = self.items.get_mut(idx) {
                    d.value = Some(value);
                    d.line = line;
                    d.span.end = end;
                }
                if self.s.ch() != self.right_outer {
                    let c = char::from(self.right_outer);
                    return Err(self.err(&format!("Missing \"{c}\" in string command")));
                }
                self.s.p2 += 1;
                Ok(())
            }
            _ => self.entry(ty, start),
        }
    }

    fn entry(&mut self, entry_type: Vec<u8>, start: usize) -> Result<(), Abort> {
        self.eat_white_or_err()?;
        self.open_delim()?;
        self.eat_white_or_err()?;
        if self.right_outer == b')' {
            self.s.scan1_white(b',');
        } else {
            self.s.scan2_white(b',', b'}');
        }
        let key = self.s.token().to_vec();
        let idx = self.items.len();
        let resume = Resume {
            line_start: self.s.line_start,
            line: self.s.line,
            p2: self.s.p2,
        };
        self.items.push(Item::Entry(Entry {
            entry_type,
            key: Some(key),
            key_line: self.s.line,
            fields: Vec::new(),
            complete: false,
            span: start..self.here(),
            resume,
        }));
        let r = self.fields(idx);
        let end = self.here();
        if let Some(Item::Entry(e)) = self.items.get_mut(idx) {
            e.span.end = end;
            e.complete = r.is_ok();
        }
        r
    }

    fn fields(&mut self, idx: usize) -> Result<(), Abort> {
        self.eat_white_or_err()?;
        while self.s.ch() != self.right_outer {
            if self.s.ch() != b',' {
                let c = char::from(self.right_outer);
                return Err(self.err(&format!("I was expecting a `,' or a `{c}'")));
            }
            self.s.p2 += 1;
            self.eat_white_or_err()?;
            if self.s.ch() == self.right_outer {
                break;
            }
            let fstart = self.here();
            let r = self.s.scan_identifier(b'=', b'=', b'=');
            self.id_check(r, "a field name")?;
            let name = self.s.token().to_vec();
            self.eat_white_or_err()?;
            if self.s.ch() != b'=' {
                return Err(self.err("I was expecting an \"=\""));
            }
            self.s.p2 += 1;
            self.eat_white_or_err()?;
            let value = self.value()?;
            let field = Field {
                name,
                value,
                span: fstart..self.here(),
                line: self.s.line,
            };
            if let Some(Item::Entry(e)) = self.items.get_mut(idx) {
                e.fields.push(field);
            }
        }
        self.s.p2 += 1;
        Ok(())
    }

    /// `scan_and_store_the_field_value_and_eat_white` (the storing happens at replay).
    fn value(&mut self) -> Result<Value, Abort> {
        let mut parts = vec![self.part()?];
        while self.s.ch() == b'#' {
            self.s.p2 += 1;
            self.eat_white_or_err()?;
            parts.push(self.part()?);
        }
        Ok(Value { parts })
    }

    /// `scan_a_field_token_and_eat_white`.
    fn part(&mut self) -> Result<Part, Abort> {
        let start = self.here();
        let part = match self.s.ch() {
            b'{' => {
                let text = self.balanced(b'}')?;
                Part::Text {
                    text,
                    span: start..self.here(),
                }
            }
            b'"' => {
                let text = self.balanced(b'"')?;
                Part::Text {
                    text,
                    span: start..self.here(),
                }
            }
            c if lex(c) == Lex::Numeric => {
                self.s.scan_nonneg_integer();
                Part::Number {
                    text: self.s.token().to_vec(),
                    span: start..self.here(),
                }
            }
            _ => {
                let r = self.s.scan_identifier(b',', self.right_outer, b'#');
                self.id_check(r, "a field part")?;
                Part::Macro {
                    name: self.s.token().to_vec(),
                    span: start..self.here(),
                    line: self.s.line,
                }
            }
        };
        self.eat_white_or_err()?;
        Ok(part)
    }

    /// `check_for_and_compress_bib_white_space` (+ `compress_bib_white`).
    fn compress(&mut self, out: &mut Vec<u8>) -> Result<(), Abort> {
        if crate::chars::is_white(self.s.ch()) || !self.s.more() {
            out.push(b' ');
            while !self.s.scan_white_space() {
                if !self.s.input_ln() {
                    return Err(self.err("Illegal end of database file"));
                }
                self.s.p2 = 0;
            }
        }
        Ok(())
    }

    /// `scan_balanced_braces` (the full, storing version): a string up to the matching
    /// `delim`, with white space compressed.
    fn balanced(&mut self, delim: u8) -> Result<Vec<u8>, Abort> {
        let mut out = Vec::new();
        self.s.p2 += 1;
        self.compress(&mut out)?;
        while self.s.ch() != delim {
            match self.s.ch() {
                b'{' => {
                    let mut level = 1usize;
                    out.push(b'{');
                    self.s.p2 += 1;
                    self.compress(&mut out)?;
                    loop {
                        let c = self.s.ch();
                        out.push(c);
                        self.s.p2 += 1;
                        match c {
                            b'}' => level -= 1,
                            b'{' => level += 1,
                            _ => {}
                        }
                        self.compress(&mut out)?;
                        if level == 0 {
                            break;
                        }
                    }
                }
                b'}' => return Err(self.err("Unbalanced braces")),
                c => {
                    out.push(c);
                    self.s.p2 += 1;
                    self.compress(&mut out)?;
                }
            }
        }
        self.s.p2 += 1;
        Ok(out)
    }
}

/// How a [`Value`] is turned into a string (bibtex.web §251–§262): the parts are
/// concatenated with white space compressed across them. `macro_value` resolves a
/// (lower-cased) macro name; `None` means undefined (it contributes nothing).
pub(crate) fn concat_value(
    value: &Value,
    mut macro_value: impl FnMut(&[u8], &Part) -> Option<std::rc::Rc<[u8]>>,
) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    for part in &value.parts {
        match part {
            Part::Text { text, .. } => {
                let t = text.as_slice();
                let t = if t.first() == Some(&b' ') && out.last() == Some(&b' ') {
                    &t[1..]
                } else {
                    t
                };
                out.extend_from_slice(t);
            }
            Part::Number { text, .. } => out.extend_from_slice(text),
            Part::Macro { name, .. } => {
                let lc = lowered(name);
                if let Some(v) = macro_value(&lc, part) {
                    for &c in v.iter() {
                        if !crate::chars::is_white(c) {
                            out.push(c);
                        } else if out.last() != Some(&b' ') {
                            out.push(b' ');
                        }
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn text(v: &Value) -> Vec<u8> {
        concat_value(v, |_, _| None)
    }

    // SPEC §7.1: .bib syntax
    #[test]
    fn s7_1_entries_strings_preambles() {
        let f = BibFile::parse(
            "t.bib",
            "junk @string{foo = \"Foo\"}\n@Article(k1,\n title = {A  {B\n  C}} # foo,\n year = 1999)\n@comment{x}\n@preamble{\"\\def\\x{}\"}\n",
        );
        assert!(f.messages.is_empty(), "{:?}", f.messages);
        assert_eq!(f.items.len(), 3);
        let Item::Entry(e) = &f.items[1] else {
            panic!()
        };
        assert_eq!(e.entry_type, b"Article");
        assert_eq!(e.key.as_deref(), Some(&b"k1"[..]));
        assert!(e.complete);
        assert_eq!(text(&e.fields[0].value), b"A {B C}");
        assert_eq!(text(&e.fields[1].value), b"1999");
        let Item::Preamble(p) = &f.items[2] else {
            panic!()
        };
        assert_eq!(text(&p.value), b"\\def\\x{}");
    }

    #[test]
    fn s7_1_errors_resume_at_next_at_sign() {
        let f = BibFile::parse(
            "t.bib",
            "@misc{a, title = {x}} junk}\n@misc{b, title = {y}}} @misc{c, note = {z}}\n",
        );
        // keep: the stray `}` after entry b is ignored (outside entries); entry c on the last
        // line is not read, as in BibTeX (eof is tested after each entry)
        let keys: Vec<_> = f.entries().filter_map(|e| e.key.clone()).collect();
        assert_eq!(keys, vec![b"a".to_vec(), b"b".to_vec()]);
        let f = BibFile::parse("t.bib", "@misc{a, title = {x} junk = {y}}\n@misc{b}\n");
        assert_eq!(f.messages.len(), 1);
        let e: Vec<_> = f.entries().collect();
        assert!(!e[0].complete);
        assert_eq!(e[0].fields.len(), 1);
        assert_eq!(e[1].key.as_deref(), Some(&b"b"[..]));
    }

    #[test]
    fn s7_1_concatenation_compresses_white_space() {
        let f = BibFile::parse("t.bib", "@misc{a, t = \"x \" # \" y\" # {  z  }}\n");
        let e = f.entries().next().unwrap();
        assert_eq!(text(&e.fields[0].value), b"x y z ");
    }
}
