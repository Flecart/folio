//! `format.name$` and `num.names$` (bibtex.web §379–§427).
//!
//! A name list is split at the word "and" (any case) surrounded by white space at
//! brace level 0. A name is split into tokens at white space, `~`, `-` and commas;
//! commas determine the syntax ("First von Last", "von Last, First",
//! "von Last, Jr, First"). The format string's brace groups `{ff ...}`, `{vv ...}`,
//! `{ll ...}`, `{jj ...}` (or single letters for abbreviations) produce the parts.
//!
//! This is a literal port, including BibTeX's use of shared global state (the brace
//! level and the token-separator array survive between calls), so that even odd
//! inputs give BibTeX's results.

use crate::chars::{is_white, lex, special, Lex, Special};
use crate::interp::{Interp, Lit};

/// The parsed parts of one name (token index ranges).
#[derive(Debug, Default)]
struct Parts {
    first_start: isize,
    first_end: isize,
    von_start: isize,
    von_end: isize,
    last_end: isize,
    jr_end: isize,
}

/// One name split into tokens.
#[derive(Debug, Default)]
struct Name {
    /// The name without white space, separators and commas at brace level 0.
    buf: Vec<u8>,
    /// Token start offsets in `buf`, plus an end marker.
    tok: Vec<usize>,
}

impl Name {
    fn token(&self, i: isize) -> (usize, usize) {
        if i < 0 {
            return (0, 0);
        }
        let i = i as usize;
        match (self.tok.get(i), self.tok.get(i + 1)) {
            (Some(&a), Some(&b)) => (a, b),
            _ => (0, 0),
        }
    }
}

impl Interp<'_> {
    /// `name_scan_for_and`: from `*p`, finds the end of the current name (just past
    /// the "and", or the end of the string).
    fn scan_for_and(&mut self, buf: &[u8], p: &mut usize, whole: &[u8]) {
        self.brace_level = 0;
        let mut preceding_white = false;
        let mut and_found = false;
        while !and_found && *p < buf.len() {
            match buf[*p] {
                b'a' | b'A' => {
                    *p += 1;
                    if preceding_white
                        && *p + 3 <= buf.len()
                        && matches!(buf[*p], b'n' | b'N')
                        && matches!(buf[*p + 1], b'd' | b'D')
                        && is_white(buf[*p + 2])
                    {
                        *p += 2;
                        and_found = true;
                    }
                    preceding_white = false;
                }
                b'{' => {
                    self.brace_level += 1;
                    *p += 1;
                    while self.brace_level > 0 && *p < buf.len() {
                        match buf[*p] {
                            b'}' => self.brace_level -= 1,
                            b'{' => self.brace_level += 1,
                            _ => {}
                        }
                        *p += 1;
                    }
                    preceding_white = false;
                }
                b'}' => {
                    self.decr_brace_level(whole);
                    *p += 1;
                    preceding_white = false;
                }
                c => {
                    *p += 1;
                    preceding_white = is_white(c);
                }
            }
        }
        self.check_brace_level(whole);
    }

    /// The `(start, end-after-and)` bounds of every name of a brace-balanced list, cached
    /// for the last list seen (styles format the names of one list one by one).
    fn name_bounds(
        &mut self,
        names: &crate::interp::BStr,
    ) -> Option<std::rc::Rc<[(usize, usize)]>> {
        if let Some((s, b)) = &self.name_cache {
            if s == names {
                return b.clone();
            }
        }
        let balanced = {
            let mut d = 0i32;
            names.iter().all(|&c| {
                match c {
                    b'{' => d += 1,
                    b'}' => d -= 1,
                    _ => {}
                }
                d >= 0
            }) && d == 0
        };
        let bounds = balanced.then(|| {
            let saved = self.brace_level;
            let mut v = Vec::new();
            let mut p = 0usize;
            while p < names.len() {
                let x = p;
                self.scan_for_and(names, &mut p, names);
                v.push((x, p));
            }
            self.brace_level = saved;
            std::rc::Rc::from(v)
        });
        self.name_cache = Some((names.clone(), bounds.clone()));
        bounds
    }

    /// `num.names$`.
    pub(crate) fn num_names(&mut self, s: &crate::interp::BStr) -> i32 {
        if let Some(b) = self.name_bounds(s) {
            self.brace_level = 0;
            return i32::try_from(b.len()).unwrap_or(i32::MAX);
        }
        let mut p = 0usize;
        let mut n = 0i32;
        while p < s.len() {
            self.scan_for_and(s, &mut p, s);
            n += 1;
        }
        n
    }

    /// `format.name$`.
    pub(crate) fn x_format_name(&mut self) {
        let l1 = self.pop();
        let l2 = self.pop();
        let l3 = self.pop();
        let (Lit::Str(fmt), Lit::Int(which), Lit::Str(names)) = (&l1, &l2, &l3) else {
            match (&l1, &l2) {
                (Lit::Str(_), Lit::Int(_)) => self.wrong(&l3, "a string"),
                (Lit::Str(_), _) => self.wrong(&l2, "an integer"),
                _ => self.wrong(&l1, "a string"),
            }
            self.push_null();
            return;
        };
        let (fmt, which, names) = (fmt.clone(), *which, names.clone());
        let buf: &[u8] = &names;
        // isolate the desired name
        let mut p = 0usize;
        let mut xptr = 0usize;
        let mut num = 0i32;
        let mut empty = which <= 0 && !buf.is_empty();
        if let Some(bounds) = self.name_bounds(&names) {
            // a brace-balanced list scanned before: same result, no side effects
            // beyond the brace level (0)
            let k = usize::try_from(which).unwrap_or(0).min(bounds.len());
            if k > 0 {
                num = k as i32;
                (xptr, p) = bounds[k - 1];
            }
            self.brace_level = 0;
        } else {
            while num < which && p < buf.len() {
                num += 1;
                xptr = p;
                self.scan_for_and(buf, &mut p, &names);
            }
        }
        if p < buf.len() {
            if p >= 4 {
                p -= 4;
            } else {
                empty = true;
            }
        }
        if num < which {
            let w = if which == 1 {
                "There is no name in \"".to_owned()
            } else {
                format!("There aren't {which} names in \"")
            };
            self.ex_err(format!("{w}{}\"", String::from_utf8_lossy(&names)));
        }
        if empty {
            p = xptr;
        }
        // remove trailing junk (TeX Live's bibtex.ch removed the leading-junk loop)
        while p > xptr {
            match lex(buf[p - 1]) {
                Lex::White | Lex::Sep => p -= 1,
                _ if buf[p - 1] == b',' => {
                    self.ex_err(format!(
                        "Name {which} in \"{}\" has a comma at the end",
                        String::from_utf8_lossy(&names)
                    ));
                    p -= 1;
                }
                _ => break,
            }
        }
        let (name, commas) = self.tokenize(&buf[xptr..p], which, &names);
        let parts = self.find_parts(&name, &commas);
        let out = self.format_parts(&fmt, &name, &parts);
        self.push_bytes(&out);
    }

    /// `Copy name and count commas to determine syntax`. Returns the name and
    /// `(num_commas, comma1, comma2)`.
    fn tokenize(&mut self, src: &[u8], which: i32, whole: &[u8]) -> (Name, (usize, usize, usize)) {
        let mut name = Name::default();
        let mut num_commas = 0usize;
        let (mut comma1, mut comma2) = (0usize, 0usize);
        let mut num_tokens = 0usize;
        let mut starting = true;
        let mut x = 0usize;
        let set_sep = |me: &mut Self, i: usize, c: u8| {
            if me.name_sep_char.len() <= i {
                me.name_sep_char.resize(i + 1, b' ');
            }
            me.name_sep_char[i] = c;
        };
        while x < src.len() {
            match src[x] {
                b',' => {
                    if num_commas == 2 {
                        self.ex_err(format!(
                            "Too many commas in name {which} of \"{}\"",
                            String::from_utf8_lossy(whole)
                        ));
                    } else {
                        num_commas += 1;
                        if num_commas == 1 {
                            comma1 = num_tokens;
                        } else {
                            comma2 = num_tokens;
                        }
                        set_sep(self, num_tokens, b',');
                    }
                    x += 1;
                    starting = true;
                }
                b'{' => {
                    self.brace_level += 1;
                    if starting {
                        name.tok.push(name.buf.len());
                        num_tokens += 1;
                    }
                    name.buf.push(b'{');
                    x += 1;
                    while self.brace_level > 0 && x < src.len() {
                        match src[x] {
                            b'}' => self.brace_level -= 1,
                            b'{' => self.brace_level += 1,
                            _ => {}
                        }
                        name.buf.push(src[x]);
                        x += 1;
                    }
                    starting = false;
                }
                b'}' => {
                    if starting {
                        name.tok.push(name.buf.len());
                        num_tokens += 1;
                    }
                    self.ex_err(format!(
                        "Name {which} of \"{}\" isn't brace balanced",
                        String::from_utf8_lossy(whole)
                    ));
                    x += 1;
                    starting = false;
                }
                c => match lex(c) {
                    Lex::White => {
                        if !starting {
                            set_sep(self, num_tokens, b' ');
                        }
                        x += 1;
                        starting = true;
                    }
                    Lex::Sep => {
                        if !starting {
                            set_sep(self, num_tokens, c);
                        }
                        x += 1;
                        starting = true;
                    }
                    _ => {
                        if starting {
                            name.tok.push(name.buf.len());
                            num_tokens += 1;
                        }
                        name.buf.push(c);
                        x += 1;
                        starting = false;
                    }
                },
            }
        }
        name.tok.push(name.buf.len());
        if self.name_sep_char.len() <= num_tokens {
            self.name_sep_char.resize(num_tokens + 1, b' ');
        }
        (name, (num_commas, comma1, comma2))
    }

    fn sep(&self, i: isize) -> u8 {
        usize::try_from(i)
            .ok()
            .and_then(|i| self.name_sep_char.get(i))
            .copied()
            .unwrap_or(b' ')
    }

    /// `Find the parts of the name`.
    fn find_parts(&self, name: &Name, commas: &(usize, usize, usize)) -> Parts {
        let num_tokens = name.tok.len() as isize - 1;
        let mut p = Parts::default();
        match commas.0 {
            0 => {
                p.first_start = 0;
                p.last_end = num_tokens;
                p.jr_end = p.last_end;
                p.von_start = 0;
                let mut found = false;
                while p.von_start < p.last_end - 1 {
                    let (a, b) = name.token(p.von_start);
                    if von_token_found(&name.buf[a..b]) {
                        self.von_end_last_start(name, &mut p);
                        found = true;
                        break;
                    }
                    p.von_start += 1;
                }
                if !found {
                    while p.von_start > 0 {
                        let c = self.sep(p.von_start);
                        if lex(c) != Lex::Sep || c == b'~' {
                            break;
                        }
                        p.von_start -= 1;
                    }
                    p.von_end = p.von_start;
                }
                p.first_end = p.von_start;
            }
            n => {
                p.von_start = 0;
                p.last_end = commas.1 as isize;
                p.jr_end = if n == 1 {
                    p.last_end
                } else {
                    commas.2 as isize
                };
                p.first_start = p.jr_end;
                p.first_end = num_tokens;
                self.von_end_last_start(name, &mut p);
            }
        }
        p
    }

    /// `von_name_ends_and_last_name_starts_stuff`.
    #[allow(clippy::unused_self)]
    fn von_end_last_start(&self, name: &Name, p: &mut Parts) {
        p.von_end = p.last_end - 1;
        while p.von_end > p.von_start {
            let (a, b) = name.token(p.von_end - 1);
            if von_token_found(&name.buf[a..b]) {
                return;
            }
            p.von_end -= 1;
        }
    }

    /// `figure_out_the_formatted_name`.
    #[allow(clippy::too_many_lines)] // a literal port of §411–§427
    fn format_parts(&mut self, fmt: &[u8], name: &Name, parts: &Parts) -> Vec<u8> {
        let mut out: Vec<u8> = Vec::new();
        let mut level = 0i32;
        let mut sp = 0usize;
        let end = fmt.len();
        while sp < end {
            if fmt[sp] == b'{' {
                level += 1;
                sp += 1;
                // first pass: what this group outputs
                let group = sp;
                let mut alpha_found = false;
                let mut double = false;
                let mut end_of_group = false;
                let mut to_be_written = true;
                let (mut cur, mut last) = (0isize, 0isize);
                while !end_of_group && sp < end {
                    let c = fmt[sp];
                    if lex(c) == Lex::Alpha {
                        sp += 1;
                        if alpha_found {
                            self.illegal_letter(fmt);
                            to_be_written = false;
                        } else {
                            let next = fmt.get(sp).copied().unwrap_or(0).to_ascii_lowercase();
                            let range = match c.to_ascii_lowercase() {
                                b'f' => Some((parts.first_start, parts.first_end)),
                                b'v' => Some((parts.von_start, parts.von_end)),
                                b'l' => Some((parts.von_end, parts.last_end)),
                                b'j' => Some((parts.last_end, parts.jr_end)),
                                _ => None,
                            };
                            if let Some((a, b)) = range {
                                cur = a;
                                last = b;
                                if cur == last {
                                    to_be_written = false;
                                }
                                if next == c.to_ascii_lowercase() {
                                    double = true;
                                }
                            } else {
                                self.illegal_letter(fmt);
                                to_be_written = false;
                            }
                            if double {
                                sp += 1;
                            }
                        }
                        alpha_found = true;
                    } else if c == b'}' {
                        level -= 1;
                        sp += 1;
                        end_of_group = true;
                    } else if c == b'{' {
                        level += 1;
                        sp += 1;
                        skip_deeper(fmt, &mut sp, &mut level);
                    } else {
                        sp += 1;
                    }
                }
                if end_of_group && to_be_written {
                    // second pass: output it
                    self.ex_buf_xptr = out.len();
                    let mut q = group;
                    let mut lvl = 1i32;
                    while lvl > 0 && q < end {
                        let c = fmt[q];
                        if lex(c) == Lex::Alpha && lvl == 1 {
                            q += 1;
                            if double {
                                q += 1;
                            }
                            let mut use_default = true;
                            let mut x1 = q;
                            let mut x2 = q;
                            if fmt.get(q) == Some(&b'{') {
                                use_default = false;
                                lvl += 1;
                                q += 1;
                                x1 = q;
                                skip_deeper(fmt, &mut q, &mut lvl);
                                x2 = q - 1;
                            }
                            while cur < last {
                                let (a, b) = name.token(cur);
                                let tok = &name.buf[a..b];
                                if double {
                                    out.extend_from_slice(tok);
                                } else {
                                    abbreviate(tok, &mut out);
                                }
                                cur += 1;
                                if cur < last {
                                    if use_default {
                                        if !double {
                                            out.push(b'.');
                                        }
                                        let sepc = self.sep(cur);
                                        if lex(sepc) == Lex::Sep {
                                            out.push(sepc);
                                        } else if cur == last - 1
                                            || !self.enough_text_chars(&out, 3)
                                        {
                                            out.push(b'~');
                                        } else {
                                            out.push(b' ');
                                        }
                                    } else {
                                        out.extend_from_slice(&fmt[x1..x2]);
                                    }
                                }
                            }
                            if !use_default {
                                q = x2 + 1;
                            }
                        } else if c == b'}' {
                            lvl -= 1;
                            q += 1;
                            if lvl > 0 {
                                out.push(b'}');
                            }
                        } else if c == b'{' {
                            lvl += 1;
                            q += 1;
                            out.push(b'{');
                        } else {
                            out.push(c);
                            q += 1;
                        }
                    }
                    if out.last() == Some(&b'~') {
                        // a discretionary tie
                        out.pop();
                        if out.last() == Some(&b'~') {
                        } else if !self.enough_text_chars(&out, 3) {
                            out.push(b'~');
                        } else {
                            out.push(b' ');
                        }
                    }
                }
            } else if fmt[sp] == b'}' {
                self.braces_unbalanced(fmt);
                sp += 1;
            } else {
                out.push(fmt[sp]);
                sp += 1;
            }
        }
        if level > 0 {
            self.braces_unbalanced(fmt);
        }
        out
    }

    fn illegal_letter(&mut self, fmt: &[u8]) {
        self.ex_err(format!(
            "The format string \"{}\" has an illegal brace-level-1 letter",
            String::from_utf8_lossy(fmt)
        ));
    }

    /// `enough_text_chars`: whether `out[ex_buf_xptr..]` has at least `n` text
    /// characters (a special character counts as one; braces count too). Uses and
    /// changes the shared brace level, as BibTeX does.
    fn enough_text_chars(&mut self, out: &[u8], n: i32) -> bool {
        let mut num = 0i32;
        let mut y = self.ex_buf_xptr;
        let end = out.len();
        while y < end && num < n {
            y += 1;
            if out[y - 1] == b'{' {
                self.brace_level += 1;
                if self.brace_level == 1 && y < end && out[y] == b'\\' {
                    y += 1;
                    while y < end && self.brace_level > 0 {
                        match out[y] {
                            b'}' => self.brace_level -= 1,
                            b'{' => self.brace_level += 1,
                            _ => {}
                        }
                        y += 1;
                    }
                }
            } else if out[y - 1] == b'}' {
                self.brace_level -= 1;
            }
            num += 1;
        }
        num >= n
    }
}

/// `skip_stuff_at_sp_brace_level_greater_than_one`.
fn skip_deeper(fmt: &[u8], sp: &mut usize, level: &mut i32) {
    while *level > 1 && *sp < fmt.len() {
        match fmt[*sp] {
            b'}' => *level -= 1,
            b'{' => *level += 1,
            _ => {}
        }
        *sp += 1;
    }
}

/// `Finally output an abbreviated token`: its first letter, or its first special
/// character `{\..}` entire.
fn abbreviate(tok: &[u8], out: &mut Vec<u8>) {
    let mut p = 0usize;
    while p < tok.len() {
        if lex(tok[p]) == Lex::Alpha {
            out.push(tok[p]);
            return;
        }
        if tok[p] == b'{' && p + 1 < tok.len() && tok[p + 1] == b'\\' {
            out.extend_from_slice(b"{\\");
            p += 2;
            let mut level = 1i32;
            while p < tok.len() && level > 0 {
                match tok[p] {
                    b'}' => level -= 1,
                    b'{' => level += 1,
                    _ => {}
                }
                out.push(tok[p]);
                p += 1;
            }
            return;
        }
        p += 1;
    }
}

/// `von_token_found`: the token's first brace-level-0 letter (or brace-level-1
/// special character) is lower case.
fn von_token_found(tok: &[u8]) -> bool {
    let mut level = 0i32;
    let mut p = 0usize;
    let x = tok.len();
    while p < x {
        let c = tok[p];
        if c.is_ascii_uppercase() {
            return false;
        } else if c.is_ascii_lowercase() {
            return true;
        } else if c == b'{' {
            level += 1;
            p += 1;
            if p + 2 < x && tok[p] == b'\\' {
                p += 1;
                let y = p;
                while p < x && lex(tok[p]) == Lex::Alpha {
                    p += 1;
                }
                if let Some(sp) = special(&tok[y..p]) {
                    return !matches!(
                        sp,
                        Special::OeUpper
                            | Special::AeUpper
                            | Special::AaUpper
                            | Special::OUpper
                            | Special::LUpper
                    );
                }
                while p < x && level > 0 {
                    let c = tok[p];
                    if c.is_ascii_uppercase() {
                        return false;
                    } else if c.is_ascii_lowercase() {
                        return true;
                    } else if c == b'}' {
                        level -= 1;
                    } else if c == b'{' {
                        level += 1;
                    }
                    p += 1;
                }
                return false;
            }
            while level > 0 && p < x {
                match tok[p] {
                    b'}' => level -= 1,
                    b'{' => level += 1,
                    _ => {}
                }
                p += 1;
            }
        } else {
            p += 1;
        }
    }
    false
}
