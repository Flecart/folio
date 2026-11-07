//! The lexer (SPEC §2).
//!
//! The lexer is a cursor over one UTF-8 file. Character classes are fixed (§2.2); the only
//! state is the lexical `@`-letter switch (§2.3), the expl3 letter switch (§2.3), the
//! "skip whitespace after a control word" flag and the "current line is blank so far"
//! flag used for paragraph breaks (§2.4). All of it lives in [`LexState`], which is `Copy`,
//! so the parser can snapshot it and restart the lexer at any token boundary. That is how
//! verbatim material (§2.5) is read: the parser, which knows from the command or
//! environment *name* that an argument or body is verbatim, asks the lexer for the raw
//! text and restarts lexing after it. No runtime state is involved.
//!
//! The lexer never panics and never reports diagnostics itself: problems are returned as
//! [`TokenKind::Error`] tokens or [`RawError`]s, and the parser reports them when it
//! consumes them (so look-ahead that is later discarded cannot produce spurious errors).

/// Lexical errors, carried by [`TokenKind::Error`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LexError {
    /// A `\` as the last character of the input.
    TrailingBackslash,
}

/// The kind of a token. Borrowed strings point into the source text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TokenKind<'s> {
    /// `\` followed by letters (and `@` when it is a letter, §2.3). Holds the name
    /// without the backslash.
    ControlWord(&'s str),
    /// `\` followed by one non-letter character. A backslash followed by a space, tab or
    /// line end is the control space and is reported as `' '`.
    ControlSymbol(char),
    /// `{`
    BeginGroup,
    /// `}`
    EndGroup,
    /// `$` (a `$$` pair is two tokens; the parser combines them).
    MathShift,
    /// `&`
    AlignTab,
    /// `^`
    Superscript,
    /// `_`
    Subscript,
    /// `~` (non-breaking space)
    Active,
    /// A run of `#` characters, optionally followed by a digit `1`..`9`.
    Param {
        /// Number of `#` characters (1 for `#1`, 2 for `##1`, ...).
        hashes: u8,
        /// The parameter number, if a digit `1`..`9` follows.
        digit: Option<u8>,
    },
    /// A run of whitespace without a blank line (§2.4).
    Space,
    /// Whitespace containing at least one blank line (§2.4).
    ParBreak,
    /// `%` comment; holds the text after `%`, without the line end.
    Comment(&'s str),
    /// A run of letter/other characters (no specials, no whitespace).
    Text(&'s str),
    /// A lexical error.
    Error(LexError),
    /// End of input.
    Eof,
}

/// A token with its byte range in the file (SPEC §2.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Token<'s> {
    /// What kind of token this is.
    pub kind: TokenKind<'s>,
    /// Byte offset of the first byte.
    pub start: u32,
    /// Byte offset one past the last byte.
    pub end: u32,
}

/// The complete lexer state. `Copy`, so it can be snapshotted per token.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)] // independent lexical switches, snapshotted per token
pub struct LexState {
    /// `@` is a letter (inside `.sty`/`.cls`, or between `\makeatletter` and
    /// `\makeatother`; §2.3).
    pub at_letter: bool,
    /// `_` and `:` are letters and whitespace is ignored (between `\ExplSyntaxOn` and
    /// `\ExplSyntaxOff`; §2.3). Recognised only so that the region can be reported.
    pub expl: bool,
    /// Whitespace directly ahead follows a control word (or control space) and is skipped,
    /// except that a blank line still produces a paragraph break (§2.4).
    pub skip_ws: bool,
    /// The current line has had non-whitespace content (used to find blank lines).
    pub line_has_content: bool,
    /// The `at_letter` values saved by the open `\FolioPackage` regions (a bit stack;
    /// §5.8: package code is lexed with `@` as a letter, and the state outside is
    /// restored at `\FolioEndPackage`).
    pub pkg_saved: u32,
    /// Number of open `\FolioPackage` regions.
    pub pkg_depth: u8,
}

/// Initial configuration of a lexer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LexConfig {
    /// Start with `@` as a letter (set for `.sty` and `.cls` files, §2.3).
    pub at_letter: bool,
}

/// Errors from the raw (verbatim) readers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RawError {
    /// No closing delimiter before the end of the line (or input).
    Unterminated,
    /// The delimiter character is not allowed (letter, whitespace, end of input).
    BadDelimiter,
}

/// The result of reading a raw verbatim argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawArg {
    /// The opening delimiter (`{` for the braced form).
    pub open: char,
    /// Byte offset of the opening delimiter.
    pub start: usize,
    /// Byte range of the content between the delimiters.
    pub body: (usize, usize),
    /// Byte offset just past the closing delimiter (or where reading stopped).
    pub end: usize,
    /// Set if the argument was malformed; `body`/`end` are then a best-effort recovery.
    pub error: Option<RawError>,
}

/// A lexer over one source text.
#[derive(Clone, Debug)]
pub struct Lexer<'s> {
    /// The text the lexer may read: `full` up to the innermost fence (§10 containment).
    src: &'s str,
    full: &'s str,
    pos: usize,
    state: LexState,
}

/// `true` if the line starting at `i` holds only blanks (or the text ends there).
fn blank_line_after(b: &[u8], i: usize) -> bool {
    let mut j = i;
    while j < b.len() {
        match b[j] {
            b' ' | b'\t' | b'\r' => j += 1,
            b'\n' => return true,
            _ => return false,
        }
    }
    false
}

fn is_ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C')
}

fn is_special(c: char, st: LexState) -> bool {
    match c {
        '\\' | '{' | '}' | '$' | '&' | '#' | '^' | '~' | '%' => true,
        '_' => !st.expl,
        _ => is_ws(c),
    }
}

fn is_letter(c: char, st: LexState) -> bool {
    c.is_ascii_alphabetic() || (c == '@' && st.at_letter) || ((c == '_' || c == ':') && st.expl)
}

impl<'s> Lexer<'s> {
    /// A lexer at the start of `src`. A leading byte-order mark is skipped.
    pub fn new(src: &'s str, config: LexConfig) -> Self {
        let pos = if src.starts_with('\u{FEFF}') { 3 } else { 0 };
        Lexer {
            src,
            full: src,
            pos,
            state: LexState {
                at_letter: config.at_letter,
                ..LexState::default()
            },
        }
    }

    /// The source text.
    pub fn source(&self) -> &'s str {
        self.full
    }

    /// The offset the lexer stops at: the end of the text, or a fence set with
    /// [`Lexer::set_end`].
    pub fn end(&self) -> usize {
        self.src.len()
    }

    /// Makes the lexer (and every raw reader) stop at byte `end`, as if the text ended
    /// there; `end` is clamped to the text and moved back to a character boundary. The
    /// parser uses it to contain a region (a spliced package, the preamble) so that
    /// nothing opened inside it can consume what follows (SPEC §10).
    pub fn set_end(&mut self, end: usize) {
        let mut e = end.min(self.full.len());
        while !self.full.is_char_boundary(e) {
            e -= 1;
        }
        self.src = &self.full[..e];
        self.pos = self.pos.min(e);
    }

    /// Current byte position.
    pub fn pos(&self) -> usize {
        self.pos
    }

    /// Current state.
    pub fn state(&self) -> LexState {
        self.state
    }

    /// Restarts lexing at byte `pos` with `state`. `pos` is clamped to the input and moved
    /// back to a character boundary if necessary.
    pub fn reset(&mut self, pos: usize, state: LexState) {
        let mut p = pos.min(self.src.len());
        while !self.src.is_char_boundary(p) {
            p -= 1;
        }
        self.pos = p;
        self.state = state;
    }

    fn peek_char(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn char_at(&self, pos: usize) -> Option<char> {
        self.src.get(pos..).and_then(|s| s.chars().next())
    }

    fn tok(&self, kind: TokenKind<'s>, start: usize) -> Token<'s> {
        Token {
            kind,
            start: start as u32,
            end: self.pos as u32,
        }
    }

    /// Consumes one line end (`\n`, `\r\n` or `\r`) at the cursor, if present.
    fn eat_newline(&mut self) -> bool {
        let rest = &self.src.as_bytes()[self.pos..];
        if rest.starts_with(b"\r\n") {
            self.pos += 2;
            true
        } else if rest.first().is_some_and(|&b| b == b'\n' || b == b'\r') {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    /// Consumes a whitespace run; returns `true` if it contained a blank line (§2.4).
    fn eat_whitespace(&mut self) -> bool {
        let mut par = false;
        while let Some(c) = self.peek_char() {
            if !is_ws(c) {
                break;
            }
            if c == '\n' || c == '\r' {
                if !self.state.line_has_content {
                    par = true;
                }
                self.eat_newline();
                self.state.line_has_content = false;
            } else {
                self.pos += 1;
            }
        }
        par
    }

    /// Lexes the next token. Never panics; returns [`TokenKind::Eof`] at the end.
    pub fn next_token(&mut self) -> Token<'s> {
        loop {
            let start = self.pos;
            let Some(c) = self.peek_char() else {
                return self.tok(TokenKind::Eof, start);
            };
            if is_ws(c) {
                let skip = self.state.skip_ws || self.state.expl;
                self.state.skip_ws = false;
                let par = self.eat_whitespace();
                if self.state.expl {
                    continue;
                }
                if par {
                    return self.tok(TokenKind::ParBreak, start);
                }
                if skip {
                    continue;
                }
                return self.tok(TokenKind::Space, start);
            }
            self.state.skip_ws = false;
            self.state.line_has_content = true;
            self.pos += c.len_utf8();
            let kind = match c {
                '\\' => return self.lex_escape(start),
                '{' => TokenKind::BeginGroup,
                '}' => TokenKind::EndGroup,
                '$' => TokenKind::MathShift,
                '&' => TokenKind::AlignTab,
                '^' => TokenKind::Superscript,
                '_' if !self.state.expl => TokenKind::Subscript,
                '~' => TokenKind::Active,
                '#' => {
                    let mut hashes: u32 = 1;
                    while self.peek_char() == Some('#') {
                        self.pos += 1;
                        hashes += 1;
                    }
                    let digit = match self.peek_char() {
                        Some(d @ '1'..='9') => {
                            self.pos += 1;
                            Some(d as u8 - b'0')
                        }
                        _ => None,
                    };
                    TokenKind::Param {
                        hashes: hashes.min(255) as u8,
                        digit,
                    }
                }
                '%' => {
                    let body_start = self.pos;
                    let line_end = self.src[self.pos..]
                        .find(['\n', '\r'])
                        .map_or(self.src.len(), |i| self.pos + i);
                    self.pos = line_end;
                    let tok = self.tok(TokenKind::Comment(&self.src[body_start..line_end]), start);
                    // §2.2: the comment eats the line end and the next line's leading
                    // whitespace.
                    if self.eat_newline() {
                        self.state.line_has_content = false;
                        while matches!(self.peek_char(), Some(' ' | '\t' | '\x0C')) {
                            self.pos += 1;
                        }
                    }
                    return tok;
                }
                _ => {
                    // All special characters are ASCII, so scanning bytes stays on char
                    // boundaries: a non-ASCII byte is never special.
                    let b = self.src.as_bytes();
                    while self.pos < b.len() {
                        let c = b[self.pos];
                        if c < 0x80 && is_special(char::from(c), self.state) {
                            break;
                        }
                        self.pos += 1;
                    }
                    TokenKind::Text(&self.src[start..self.pos])
                }
            };
            return self.tok(kind, start);
        }
    }

    fn lex_escape(&mut self, start: usize) -> Token<'s> {
        let Some(c) = self.peek_char() else {
            return self.tok(TokenKind::Error(LexError::TrailingBackslash), start);
        };
        if is_letter(c, self.state) {
            let name_start = self.pos;
            while let Some(n) = self.peek_char() {
                if !is_letter(n, self.state) {
                    break;
                }
                self.pos += 1; // letters are ASCII
            }
            let name = &self.src[name_start..self.pos];
            match name {
                // package code is read with `@` a letter throughout: its `\makeatother`s
                // sit in macro bodies (quantumarticle's `\@maketitle`) and take effect
                // only when expanded, never while the file is read (§2.3, D-121)
                "makeatletter" | "makeatother" if self.state.pkg_depth > 0 => {}
                "makeatletter" => self.state.at_letter = true,
                "makeatother" => self.state.at_letter = false,
                "ExplSyntaxOn" => self.state.expl = true,
                "ExplSyntaxOff" => self.state.expl = false,
                "FolioPackage" if self.state.pkg_depth < 32 => {
                    let st = &mut self.state;
                    st.pkg_saved = (st.pkg_saved << 1) | u32::from(st.at_letter);
                    st.pkg_depth += 1;
                    st.at_letter = true;
                }
                "FolioEndPackage" if self.state.pkg_depth > 0 => {
                    let st = &mut self.state;
                    st.at_letter = st.pkg_saved & 1 == 1;
                    st.pkg_saved >>= 1;
                    st.pkg_depth -= 1;
                    // a region's lexical switches never leak into the document (§10)
                    st.expl = false;
                }
                _ => {}
            }
            self.state.skip_ws = true;
            return self.tok(TokenKind::ControlWord(name), start);
        }
        if c == '\n' || c == '\r' || c == ' ' || c == '\t' {
            if self.eat_newline() {
                self.state.line_has_content = false;
            } else {
                self.pos += 1;
            }
            self.state.skip_ws = true;
            return self.tok(TokenKind::ControlSymbol(' '), start);
        }
        self.pos += c.len_utf8();
        self.tok(TokenKind::ControlSymbol(c), start)
    }

    /// Skips spaces and tabs and at most one line end, starting at `pos`; returns the new
    /// position. Used before verbatim arguments, where the lexer is not running.
    pub fn skip_blanks_raw(&self, mut pos: usize) -> usize {
        let b = self.src.as_bytes();
        let mut newline = false;
        while pos < b.len() {
            match b[pos] {
                b' ' | b'\t' => pos += 1,
                b'\r' | b'\n' if !newline => {
                    newline = true;
                    pos += if b[pos..].starts_with(b"\r\n") { 2 } else { 1 };
                }
                _ => break,
            }
        }
        pos
    }

    /// Reads a raw verbatim argument starting exactly at `pos` (§2.5).
    ///
    /// If `allow_braced` and the character at `pos` is `{`, the argument extends to the
    /// matching `}` (braces nest; a backslash escapes the next character). Otherwise the
    /// character at `pos` is the delimiter and the argument ends at its next occurrence
    /// on the same line.
    pub fn read_raw_arg(&self, pos: usize, allow_braced: bool) -> RawArg {
        let pos = pos.min(self.src.len());
        let Some(open) = self.char_at(pos) else {
            return RawArg {
                open: '\0',
                start: pos,
                body: (pos, pos),
                end: pos,
                error: Some(RawError::BadDelimiter),
            };
        };
        let body_start = pos + open.len_utf8();
        if open == '{' && allow_braced {
            let mut depth = 1usize;
            let mut i = body_start;
            let b = self.src.as_bytes();
            while i < b.len() {
                match b[i] {
                    b'\\' => i += 1,
                    // a blank line ends an unterminated argument: no verbatim argument
                    // spans paragraphs, so the damage stays local (§10)
                    b'\n' if blank_line_after(b, i + 1) => {
                        return RawArg {
                            open,
                            start: pos,
                            body: (body_start, i),
                            end: i,
                            error: Some(RawError::Unterminated),
                        };
                    }
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            return RawArg {
                                open,
                                start: pos,
                                body: (body_start, i),
                                end: i + 1,
                                error: None,
                            };
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            let end = self.src.len();
            return RawArg {
                open,
                start: pos,
                body: (body_start, end),
                end,
                error: Some(RawError::Unterminated),
            };
        }
        if is_ws(open) || open.is_ascii_alphabetic() || open == '}' {
            return RawArg {
                open,
                start: pos,
                body: (pos, pos),
                end: pos,
                error: Some(RawError::BadDelimiter),
            };
        }
        let rest = &self.src[body_start..];
        let line_end = rest.find(['\n', '\r']).unwrap_or(rest.len());
        match rest[..line_end].find(open) {
            Some(i) => RawArg {
                open,
                start: pos,
                body: (body_start, body_start + i),
                end: body_start + i + open.len_utf8(),
                error: None,
            },
            None => RawArg {
                open,
                start: pos,
                body: (body_start, body_start + line_end),
                end: body_start + line_end,
                error: Some(RawError::Unterminated),
            },
        }
    }

    /// Finds the verbatim terminator `\end{name}` at or after `pos` (§2.5). Returns the
    /// byte offsets of its start and end.
    pub fn find_verbatim_end(&self, pos: usize, name: &str) -> Option<(usize, usize)> {
        let needle = format!("\\end{{{name}}}");
        let pos = pos.min(self.src.len());
        self.src
            .get(pos..)?
            .find(&needle)
            .map(|i| (pos + i, pos + i + needle.len()))
    }

    /// Like [`Lexer::find_verbatim_end`], for an opaque body in which the environment
    /// nests (`tikzpicture` inside a `\node`): the `\end{name}` that balances the
    /// `\begin{name}`s after `pos`.
    pub fn find_nested_end(&self, pos: usize, name: &str) -> Option<(usize, usize)> {
        let open = format!("\\begin{{{name}}}");
        let close = format!("\\end{{{name}}}");
        let pos = pos.min(self.src.len());
        let text = self.src.get(pos..)?;
        let mut depth = 0usize;
        let mut i = 0;
        while let Some(j) = text[i..].find('\\') {
            let at = i + j;
            let rest = &text[at..];
            if rest.starts_with(&open) {
                depth += 1;
                i = at + open.len();
            } else if rest.starts_with(&close) {
                if depth == 0 {
                    return Some((pos + at, pos + at + close.len()));
                }
                depth -= 1;
                i = at + close.len();
            } else {
                i = at + 1;
            }
        }
        None
    }
}

/// Lexes a whole text into tokens (excluding the final [`TokenKind::Eof`]). Convenience
/// for tests and tools; the parser drives a [`Lexer`] directly.
pub fn tokenize(src: &str, config: LexConfig) -> Vec<Token<'_>> {
    let mut lx = Lexer::new(src, config);
    let mut out = Vec::new();
    loop {
        let t = lx.next_token();
        if t.kind == TokenKind::Eof {
            break;
        }
        out.push(t);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use TokenKind as K;

    fn kinds(src: &str) -> Vec<TokenKind<'_>> {
        tokenize(src, LexConfig::default())
            .into_iter()
            .map(|t| t.kind)
            .collect()
    }

    #[test]
    fn s2_2_fixed_character_classes() {
        assert_eq!(
            kinds("{}$&#^_~a"),
            vec![
                K::BeginGroup,
                K::EndGroup,
                K::MathShift,
                K::AlignTab,
                K::Param {
                    hashes: 1,
                    digit: None
                },
                K::Superscript,
                K::Subscript,
                K::Active,
                K::Text("a")
            ]
        );
    }

    #[test]
    fn s2_2_comment_eats_newline_and_leading_whitespace() {
        assert_eq!(
            kinds("a% c\n   b"),
            vec![K::Text("a"), K::Comment(" c"), K::Text("b")]
        );
        assert_eq!(
            kinds("a %x\n\nb"),
            vec![
                K::Text("a"),
                K::Space,
                K::Comment("x"),
                K::ParBreak,
                K::Text("b")
            ]
        );
    }

    #[test]
    fn s2_3_control_words_and_symbols() {
        assert_eq!(
            kinds("\\foo\\\\\\,\\%\\é"),
            vec![
                K::ControlWord("foo"),
                K::ControlSymbol('\\'),
                K::ControlSymbol(','),
                K::ControlSymbol('%'),
                K::ControlSymbol('é')
            ]
        );
        assert_eq!(kinds("\\foo1"), vec![K::ControlWord("foo"), K::Text("1")]);
    }

    #[test]
    fn s2_3_at_is_a_letter_only_after_makeatletter() {
        assert_eq!(kinds("\\a@b"), vec![K::ControlWord("a"), K::Text("@b")]);
        assert_eq!(
            kinds("\\makeatletter\\a@b\\makeatother\\a@b"),
            vec![
                K::ControlWord("makeatletter"),
                K::ControlWord("a@b"),
                K::ControlWord("makeatother"),
                K::ControlWord("a"),
                K::Text("@b")
            ]
        );
        let toks = tokenize("\\a@b", LexConfig { at_letter: true });
        assert_eq!(toks[0].kind, K::ControlWord("a@b"));
    }

    #[test]
    fn s2_3_makeatother_in_package_code_is_not_read_while_lexing() {
        // D-121: `\makeatother` in a package region (in a macro body) leaves `@` a letter
        let k = kinds("\\FolioPackage{p}{}\\def\\x{\\makeatother}\\a@b\\FolioEndPackage{p}\\a@b");
        assert!(k.contains(&K::ControlWord("a@b")));
        assert_eq!(k.last(), Some(&K::Text("@b")));
    }

    #[test]
    fn s2_3_expl_syntax_letters() {
        assert_eq!(
            kinds("\\ExplSyntaxOn \\seq_new:N \\l_x a b\n\n\\ExplSyntaxOff x_y"),
            vec![
                K::ControlWord("ExplSyntaxOn"),
                K::ControlWord("seq_new:N"),
                K::ControlWord("l_x"),
                K::Text("a"),
                K::Text("b"),
                K::ControlWord("ExplSyntaxOff"),
                K::Text("x"),
                K::Subscript,
                K::Text("y"),
            ]
        );
    }

    #[test]
    fn s2_4_whitespace_after_control_word_is_skipped() {
        assert_eq!(
            kinds("\\foo   bar"),
            vec![K::ControlWord("foo"), K::Text("bar")]
        );
        assert_eq!(
            kinds("\\foo\n bar"),
            vec![K::ControlWord("foo"), K::Text("bar")]
        );
        // but not after a control symbol
        assert_eq!(
            kinds("\\, a"),
            vec![K::ControlSymbol(','), K::Space, K::Text("a")]
        );
    }

    #[test]
    fn s2_4_blank_lines_make_parbreak() {
        assert_eq!(kinds("a\nb"), vec![K::Text("a"), K::Space, K::Text("b")]);
        assert_eq!(
            kinds("a\n\nb"),
            vec![K::Text("a"), K::ParBreak, K::Text("b")]
        );
        assert_eq!(
            kinds("a \n \t \n\n  b"),
            vec![K::Text("a"), K::ParBreak, K::Text("b")]
        );
        assert_eq!(
            kinds("a\r\n\r\nb"),
            vec![K::Text("a"), K::ParBreak, K::Text("b")]
        );
        assert_eq!(
            kinds("\\foo\n\nb"),
            vec![K::ControlWord("foo"), K::ParBreak, K::Text("b")]
        );
        assert_eq!(kinds("a   b"), vec![K::Text("a"), K::Space, K::Text("b")]);
    }

    #[test]
    fn s2_4_control_space_skips_following_whitespace() {
        assert_eq!(
            kinds("\\TeX\\  x"),
            vec![K::ControlWord("TeX"), K::ControlSymbol(' '), K::Text("x")]
        );
        assert_eq!(
            kinds("a\\\nb"),
            vec![K::Text("a"), K::ControlSymbol(' '), K::Text("b")]
        );
    }

    #[test]
    fn s2_6_every_token_has_a_span() {
        let src = "\\foo{ab} %c\n$x$";
        let toks = tokenize(src, LexConfig::default());
        let spans: Vec<&str> = toks
            .iter()
            .map(|t| &src[t.start as usize..t.end as usize])
            .collect();
        assert_eq!(
            spans,
            vec!["\\foo", "{", "ab", "}", " ", "%c", "$", "x", "$"]
        );
    }

    #[test]
    fn params() {
        assert_eq!(
            kinds("#1##2####3#"),
            vec![
                K::Param {
                    hashes: 1,
                    digit: Some(1)
                },
                K::Param {
                    hashes: 2,
                    digit: Some(2)
                },
                K::Param {
                    hashes: 4,
                    digit: Some(3)
                },
                K::Param {
                    hashes: 1,
                    digit: None
                },
            ]
        );
    }

    #[test]
    fn trailing_backslash_is_an_error_token() {
        assert_eq!(
            kinds("a\\"),
            vec![K::Text("a"), K::Error(LexError::TrailingBackslash)]
        );
    }

    #[test]
    fn s2_5_raw_readers() {
        let src = "|a b|x {a{b}\\}c} +no end\n";
        let lx = Lexer::new(src, LexConfig::default());
        let a = lx.read_raw_arg(0, true);
        assert_eq!(&src[a.body.0..a.body.1], "a b");
        assert_eq!(a.end, 5);
        let b = lx.read_raw_arg(7, true);
        assert_eq!(&src[b.body.0..b.body.1], "a{b}\\}c");
        assert!(b.error.is_none());
        let c = lx.read_raw_arg(17, true);
        assert_eq!(c.error, Some(RawError::Unterminated));
        let d = lx.read_raw_arg(1, true);
        assert_eq!(d.error, Some(RawError::BadDelimiter));
        assert_eq!(lx.find_verbatim_end(0, "x"), None);
        let lx = Lexer::new("ab\\end{verbatim}c", LexConfig::default());
        assert_eq!(lx.find_verbatim_end(0, "verbatim"), Some((2, 16)));
    }

    #[test]
    fn bom_is_skipped() {
        assert_eq!(kinds("\u{FEFF}a"), vec![K::Text("a")]);
    }
}
