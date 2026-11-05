//! The built-in functions (bibtex.web §325–§463), except the name functions
//! (`names.rs`).

use crate::chars::{
    char_width, is_white, lex, special, Lex, Special, AE_WIDTH, OE_WIDTH, SS_WIDTH, UPPER_AE_WIDTH,
    UPPER_OE_WIDTH,
};
use crate::interp::{BStr, Builtin, Interp, Lit, Stop};
use crate::message::{codes, Severity};

/// Case-conversion types of `change.case$`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Conv {
    TitleLowers,
    AllLowers,
    AllUppers,
    Bad,
}

impl Interp<'_> {
    /// Pops a string; otherwise complains, pushes the null string and returns `None`.
    fn pop_str_or_null(&mut self) -> Option<BStr> {
        match self.pop() {
            Lit::Str(s) => Some(s),
            l => {
                self.wrong(&l, "a string");
                self.push_null();
                None
            }
        }
    }

    /// Pops an integer; otherwise complains and returns `None`.
    fn pop_int(&mut self) -> (Option<i32>, Lit) {
        match self.pop() {
            Lit::Int(i) => (Some(i), Lit::Int(i)),
            l => (None, l),
        }
    }

    /// `decr_brace_level`.
    pub(crate) fn decr_brace_level(&mut self, s: &[u8]) {
        if self.brace_level == 0 {
            self.braces_unbalanced(s);
        } else {
            self.brace_level -= 1;
        }
    }

    /// `check_brace_level`.
    pub(crate) fn check_brace_level(&mut self, s: &[u8]) {
        if self.brace_level > 0 {
            self.braces_unbalanced(s);
        }
    }

    /// `braces_unbalanced_complaint`.
    pub(crate) fn braces_unbalanced(&mut self, s: &[u8]) {
        self.ex_warn(
            codes::BST_WARNING,
            format!(
                "Warning--\"{}\" isn't a brace-balanced string",
                String::from_utf8_lossy(s)
            ),
        );
    }

    #[allow(clippy::too_many_lines)] // one arm per built-in
    pub(crate) fn builtin(&mut self, b: Builtin) -> Result<(), Stop> {
        match b {
            Builtin::Equals => self.x_equals(),
            Builtin::Greater | Builtin::Less | Builtin::Plus | Builtin::Minus => {
                let (a, l1) = self.pop_int();
                let (b2, l2) = self.pop_int();
                let r = match (a, b2) {
                    (Some(x), Some(y)) => match b {
                        Builtin::Greater => i32::from(y > x),
                        Builtin::Less => i32::from(y < x),
                        Builtin::Plus => y.wrapping_add(x),
                        _ => y.wrapping_sub(x),
                    },
                    (None, _) => {
                        self.wrong(&l1, "an integer");
                        0
                    }
                    (_, None) => {
                        self.wrong(&l2, "an integer");
                        0
                    }
                };
                self.push_int(r);
            }
            Builtin::Concat => {
                let l1 = self.pop();
                let l2 = self.pop();
                match (&l1, &l2) {
                    (Lit::Str(a), Lit::Str(b)) => {
                        if b.is_empty() {
                            self.push_str(a.clone());
                        } else if a.is_empty() {
                            self.push_str(b.clone());
                        } else {
                            let mut v = Vec::with_capacity(a.len() + b.len());
                            v.extend_from_slice(b);
                            v.extend_from_slice(a);
                            self.push_bytes(&v);
                        }
                    }
                    (Lit::Str(_), _) => {
                        self.wrong(&l2, "a string");
                        self.push_null();
                    }
                    _ => {
                        self.wrong(&l1, "a string");
                        self.push_null();
                    }
                }
            }
            Builtin::Gets => {
                let l1 = self.pop();
                let l2 = self.pop();
                match l1 {
                    Lit::Fn(f) => {
                        if !self.mess_with_entries && self.is_entry_var(f) {
                            self.ex_err("You can't mess with entries here");
                        } else {
                            self.assign(f, &l2);
                        }
                    }
                    l => self.wrong(&l, "a function"),
                }
            }
            Builtin::AddPeriod => {
                if let Some(s) = self.pop_str_or_null() {
                    if s.is_empty() {
                        self.push_null();
                    } else {
                        let last = s
                            .iter()
                            .rev()
                            .find(|&&c| c != b'}')
                            .copied()
                            .unwrap_or(s[0]);
                        if matches!(last, b'.' | b'?' | b'!') {
                            self.push_str(s);
                        } else {
                            let mut v = s.to_vec();
                            v.push(b'.');
                            self.push_bytes(&v);
                        }
                    }
                }
            }
            Builtin::CallType => return self.call_type(),
            Builtin::ChangeCase => self.x_change_case(),
            Builtin::ChrToInt => match self.pop() {
                Lit::Str(s) if s.len() == 1 => self.push_int(i32::from(s[0])),
                Lit::Str(s) => {
                    self.ex_err(format!(
                        "\"{}\" isn't a single character",
                        String::from_utf8_lossy(&s)
                    ));
                    self.push_int(0);
                }
                l => {
                    self.wrong(&l, "a string");
                    self.push_int(0);
                }
            },
            Builtin::Cite => {
                if self.mess_with_entries {
                    let c = self.cur_cite();
                    self.push_str(c);
                } else {
                    self.ex_err("You can't mess with entries here");
                }
            }
            Builtin::Duplicate => {
                let l = self.pop();
                self.push(l.clone());
                self.push(l);
            }
            Builtin::Empty => {
                let l = self.pop();
                let r = match &l {
                    Lit::Str(s) => i32::from(s.iter().all(|&c| is_white(c))),
                    Lit::Missing(_) => 1,
                    Lit::Empty => 0,
                    _ => {
                        let d = self.describe(&l);
                        self.ex_err(format!("{d}, not a string or missing field,"));
                        0
                    }
                };
                self.push_int(r);
            }
            Builtin::FormatName => self.x_format_name(),
            Builtin::If => {
                let l1 = self.pop();
                let l2 = self.pop();
                let l3 = self.pop();
                match (&l1, &l2, &l3) {
                    (Lit::Fn(f_else), Lit::Fn(f_then), Lit::Int(i)) => {
                        let f = if *i > 0 { *f_then } else { *f_else };
                        return self.exec(f);
                    }
                    (Lit::Fn(_), Lit::Fn(_), _) => self.wrong(&l3, "an integer"),
                    (Lit::Fn(_), _, _) => self.wrong(&l2, "a function"),
                    _ => self.wrong(&l1, "a function"),
                }
            }
            Builtin::IntToChr => match self.pop() {
                Lit::Int(i) if (0..=127).contains(&i) => {
                    self.push_bytes(&[i as u8]);
                }
                Lit::Int(i) => {
                    self.ex_err(format!("{i} isn't valid ASCII"));
                    self.push_null();
                }
                l => {
                    self.wrong(&l, "an integer");
                    self.push_null();
                }
            },
            Builtin::IntToStr => match self.pop() {
                Lit::Int(i) => {
                    let s = i.to_string();
                    self.push_bytes(s.as_bytes());
                }
                l => {
                    self.wrong(&l, "an integer");
                    self.push_null();
                }
            },
            Builtin::Missing => {
                let l = self.pop();
                if self.mess_with_entries {
                    let r = match &l {
                        Lit::Missing(_) => 1,
                        Lit::Str(_) | Lit::Empty => 0,
                        _ => {
                            let d = self.describe(&l);
                            self.ex_err(format!("{d}, not a string or missing field,"));
                            0
                        }
                    };
                    self.push_int(r);
                } else {
                    self.ex_err("You can't mess with entries here");
                }
            }
            Builtin::Newline => self.out.newline(),
            Builtin::NumNames => match self.pop() {
                Lit::Str(s) => {
                    let n = self.num_names(&s);
                    self.push_int(n);
                }
                l => {
                    self.wrong(&l, "a string");
                    self.push_int(0);
                }
            },
            Builtin::Pop => {
                self.pop();
            }
            Builtin::Preamble => {
                let mut v = Vec::new();
                for p in &self.preambles {
                    v.extend_from_slice(p);
                }
                self.push_bytes(&v);
            }
            Builtin::Purify => {
                if let Some(s) = self.pop_str_or_null() {
                    let v = self.purify(&s);
                    self.push_bytes(&v);
                }
            }
            Builtin::Quote => self.push_bytes(b"\""),
            Builtin::Skip => {}
            Builtin::Stack => self.pop_whole_stack(),
            Builtin::Substring => self.x_substring(),
            Builtin::Swap => {
                let l1 = self.pop();
                let l2 = self.pop();
                self.push(l1);
                self.push(l2);
            }
            Builtin::TextLength => match self.pop() {
                Lit::Str(s) => {
                    let n = text_length(&s);
                    self.push_int(n);
                }
                l => {
                    // BibTeX pushes the null string here, not an integer
                    self.wrong(&l, "a string");
                    self.push_null();
                }
            },
            Builtin::TextPrefix => self.x_text_prefix(),
            Builtin::Top => {
                let l = self.pop();
                let t = self.print_lit(&l);
                self.msg(Severity::Info, codes::BST_WARNING, t);
            }
            Builtin::Type => {
                if self.mess_with_entries {
                    let t = self.entry_type_name();
                    self.push_str(t);
                } else {
                    self.ex_err("You can't mess with entries here");
                }
            }
            Builtin::Warning => match self.pop() {
                Lit::Str(s) => {
                    let t = format!("Warning--{}", String::from_utf8_lossy(&s));
                    self.msg(Severity::Warning, codes::BST_WARNING, t);
                }
                l => self.wrong(&l, "a string"),
            },
            Builtin::While => {
                let body = self.pop();
                let test = self.pop();
                match (&body, &test) {
                    (Lit::Fn(b), Lit::Fn(t)) => {
                        let (b, t) = (*b, *t);
                        loop {
                            self.exec(t)?;
                            match self.pop() {
                                Lit::Int(i) if i > 0 => self.exec(b)?,
                                Lit::Int(_) => break,
                                l => {
                                    self.wrong(&l, "an integer");
                                    break;
                                }
                            }
                        }
                    }
                    (Lit::Fn(_), _) => self.wrong(&test, "a function"),
                    _ => self.wrong(&body, "a function"),
                }
            }
            Builtin::Width => match self.pop() {
                Lit::Str(s) => {
                    let w = self.width(&s);
                    self.push_int(w);
                }
                l => {
                    self.wrong(&l, "a string");
                    self.push_int(0);
                }
            },
            Builtin::Write => match self.pop() {
                Lit::Str(s) => self.out.write(&s),
                l => self.wrong(&l, "a string"),
            },
        }
        Ok(())
    }

    fn x_equals(&mut self) {
        let l1 = self.pop();
        let l2 = self.pop();
        let r = match (&l1, &l2) {
            (Lit::Int(a), Lit::Int(b)) => i32::from(a == b),
            (Lit::Str(a), Lit::Str(b)) => i32::from(a == b),
            (Lit::Empty, _) | (_, Lit::Empty) => 0,
            _ if std::mem::discriminant(&l1) != std::mem::discriminant(&l2) => {
                let d1 = self.describe(&l1);
                let d2 = self.describe(&l2);
                self.ex_err(format!("{d1}, {d2}---they aren't the same literal types"));
                0
            }
            _ => {
                let d1 = self.describe(&l1);
                self.ex_err(format!("{d1}, not an integer or a string,"));
                0
            }
        };
        self.push_int(r);
    }

    fn x_substring(&mut self) {
        let l1 = self.pop();
        let l2 = self.pop();
        let l3 = self.pop();
        let (Lit::Int(mut len), Lit::Int(mut start), Lit::Str(s)) = (&l1, &l2, &l3) else {
            let bad = match (&l1, &l2) {
                (Lit::Int(_), Lit::Int(_)) => (&l3, "a string"),
                (Lit::Int(_), _) => (&l2, "an integer"),
                _ => (&l1, "an integer"),
            };
            let (l, what) = (bad.0.clone(), bad.1);
            self.wrong(&l, what);
            self.push_null();
            return;
        };
        let s = s.clone();
        let sl = i64::try_from(s.len()).unwrap_or(i64::MAX);
        if i64::from(len) >= sl && (start == 1 || start == -1) {
            self.push_str(s);
            return;
        }
        if len <= 0 || start == 0 || i64::from(start) > sl || i64::from(start) < -sl {
            self.push_null();
            return;
        }
        let sl = sl as i32;
        let (from, to) = if start > 0 {
            if len > sl - (start - 1) {
                len = sl - (start - 1);
            }
            let from = (start - 1) as usize;
            (from, from + len as usize)
        } else {
            start = -start;
            if len > sl - (start - 1) {
                len = sl - (start - 1);
            }
            let to = (sl - (start - 1)) as usize;
            (to - len as usize, to)
        };
        self.push_bytes(&s[from..to]);
    }

    fn x_text_prefix(&mut self) {
        let l1 = self.pop();
        let l2 = self.pop();
        let (Lit::Int(n), Lit::Str(s)) = (&l1, &l2) else {
            if matches!(l1, Lit::Int(_)) {
                self.wrong(&l2, "a string");
            } else {
                self.wrong(&l1, "an integer");
            }
            self.push_null();
            return;
        };
        let n = *n;
        if n <= 0 {
            self.push_null();
            return;
        }
        let s = s.clone();
        let mut num = 0i32;
        let mut level = 0i32;
        let mut p = 0usize;
        let end = s.len();
        while p < end && num < n {
            p += 1;
            match s[p - 1] {
                b'{' => {
                    level += 1;
                    if level == 1 && p < end && s[p] == b'\\' {
                        p += 1;
                        while p < end && level > 0 {
                            match s[p] {
                                b'}' => level -= 1,
                                b'{' => level += 1,
                                _ => {}
                            }
                            p += 1;
                        }
                        num += 1;
                    }
                }
                b'}' => {
                    if level > 0 {
                        level -= 1;
                    }
                }
                _ => num += 1,
            }
        }
        let mut v = s[..p].to_vec();
        v.extend(std::iter::repeat_n(
            b'}',
            usize::try_from(level).unwrap_or(0),
        ));
        self.push_bytes(&v);
    }

    fn x_change_case(&mut self) {
        let l1 = self.pop();
        let l2 = self.pop();
        let (Lit::Str(spec), Lit::Str(s)) = (&l1, &l2) else {
            if matches!(l1, Lit::Str(_)) {
                self.wrong(&l2, "a string");
            } else {
                self.wrong(&l1, "a string");
            }
            self.push_null();
            return;
        };
        let (spec, s) = (spec.clone(), s.clone());
        let mut conv = match spec.first() {
            Some(b't' | b'T') => Conv::TitleLowers,
            Some(b'l' | b'L') => Conv::AllLowers,
            Some(b'u' | b'U') => Conv::AllUppers,
            _ => Conv::Bad,
        };
        if spec.len() != 1 || conv == Conv::Bad {
            conv = Conv::Bad;
            self.ex_err(format!(
                "{} is an illegal case-conversion string",
                String::from_utf8_lossy(&spec)
            ));
        }
        let mut buf = s.to_vec();
        self.brace_level = 0;
        let mut p = 0usize;
        while p < buf.len() {
            if buf[p] == b'{' {
                self.brace_level += 1;
                let special_ok = self.brace_level == 1
                    && p + 4 <= buf.len()
                    && buf[p + 1] == b'\\'
                    && !(conv == Conv::TitleLowers
                        && (p == 0 || (self.prev_colon && is_white(buf[p - 1]))));
                if special_ok {
                    p = self.convert_special(&mut buf, p, conv);
                }
                self.prev_colon = false;
            } else if buf[p] == b'}' {
                self.decr_brace_level(&s);
                self.prev_colon = false;
            } else if self.brace_level == 0 {
                match conv {
                    Conv::TitleLowers => {
                        if p == 0 || (self.prev_colon && is_white(buf[p - 1])) {
                        } else {
                            buf[p] = buf[p].to_ascii_lowercase();
                        }
                        if buf[p] == b':' {
                            self.prev_colon = true;
                        } else if !is_white(buf[p]) {
                            self.prev_colon = false;
                        }
                    }
                    Conv::AllLowers => buf[p] = buf[p].to_ascii_lowercase(),
                    Conv::AllUppers => buf[p] = buf[p].to_ascii_uppercase(),
                    Conv::Bad => {}
                }
            }
            p += 1;
        }
        self.check_brace_level(&s);
        self.push_bytes(&buf);
    }

    /// `Convert a special character`: `p` is at the `{`; returns the position of the
    /// last character of the special character (the loop then steps past it).
    fn convert_special(&mut self, buf: &mut Vec<u8>, mut p: usize, conv: Conv) -> usize {
        p += 1;
        while p < buf.len() && self.brace_level > 0 {
            p += 1;
            let mut x = p;
            while p < buf.len() && lex(buf[p]) == Lex::Alpha {
                p += 1;
            }
            if let Some(sp) = special(&buf[x..p]) {
                match conv {
                    Conv::TitleLowers | Conv::AllLowers => {
                        if matches!(
                            sp,
                            Special::LUpper
                                | Special::OUpper
                                | Special::OeUpper
                                | Special::AeUpper
                                | Special::AaUpper
                        ) {
                            buf[x..p].make_ascii_lowercase();
                        }
                    }
                    Conv::AllUppers => match sp {
                        Special::L | Special::O | Special::Oe | Special::Ae | Special::Aa => {
                            buf[x..p].make_ascii_uppercase();
                        }
                        Special::I | Special::J | Special::Ss => {
                            buf[x..p].make_ascii_uppercase();
                            // remove the backslash and the white space after the name
                            buf.remove(x - 1);
                            let nx = p - 1;
                            let mut q = nx;
                            while q < buf.len() && is_white(buf[q]) {
                                q += 1;
                            }
                            buf.drain(nx..q);
                            p = nx;
                        }
                        _ => {}
                    },
                    Conv::Bad => {}
                }
            }
            x = p;
            while p < buf.len() && self.brace_level > 0 && buf[p] != b'\\' {
                match buf[p] {
                    b'}' => self.brace_level -= 1,
                    b'{' => self.brace_level += 1,
                    _ => {}
                }
                p += 1;
            }
            match conv {
                Conv::TitleLowers | Conv::AllLowers => buf[x..p].make_ascii_lowercase(),
                Conv::AllUppers => buf[x..p].make_ascii_uppercase(),
                Conv::Bad => {}
            }
        }
        p.saturating_sub(1)
    }

    /// `purify$`.
    fn purify(&mut self, s: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(s.len());
        self.brace_level = 0;
        let mut p = 0usize;
        while p < s.len() {
            match lex(s[p]) {
                Lex::White | Lex::Sep => out.push(b' '),
                Lex::Alpha | Lex::Numeric => out.push(s[p]),
                _ => {
                    if s[p] == b'{' {
                        self.brace_level += 1;
                        if self.brace_level == 1 && p + 1 < s.len() && s[p + 1] == b'\\' {
                            p += 1;
                            while p < s.len() && self.brace_level > 0 {
                                p += 1;
                                let y = p;
                                while p < s.len() && lex(s[p]) == Lex::Alpha {
                                    p += 1;
                                }
                                if let Some(sp) = special(&s[y..p]) {
                                    out.push(s[y]);
                                    if matches!(
                                        sp,
                                        Special::Oe
                                            | Special::OeUpper
                                            | Special::Ae
                                            | Special::AeUpper
                                            | Special::Ss
                                    ) {
                                        out.push(s[y + 1]);
                                    }
                                }
                                while p < s.len() && self.brace_level > 0 && s[p] != b'\\' {
                                    match lex(s[p]) {
                                        Lex::Alpha | Lex::Numeric => out.push(s[p]),
                                        _ => {
                                            if s[p] == b'}' {
                                                self.brace_level -= 1;
                                            } else if s[p] == b'{' {
                                                self.brace_level += 1;
                                            }
                                        }
                                    }
                                    p += 1;
                                }
                            }
                            p -= 1;
                        }
                    } else if s[p] == b'}' && self.brace_level > 0 {
                        self.brace_level -= 1;
                    }
                }
            }
            p += 1;
        }
        out
    }

    /// `width$`.
    fn width(&mut self, s: &[u8]) -> i32 {
        let mut w = 0i32;
        self.brace_level = 0;
        let mut p = 0usize;
        while p < s.len() {
            if s[p] == b'{' {
                self.brace_level += 1;
                if self.brace_level == 1 && p + 1 < s.len() && s[p + 1] == b'\\' {
                    p += 1;
                    while p < s.len() && self.brace_level > 0 {
                        p += 1;
                        let x = p;
                        while p < s.len() && lex(s[p]) == Lex::Alpha {
                            p += 1;
                        }
                        if p < s.len() && p == x {
                            p += 1;
                        } else if let Some(sp) = special(&s[x..p]) {
                            w += match sp {
                                Special::Ss => SS_WIDTH,
                                Special::Ae => AE_WIDTH,
                                Special::Oe => OE_WIDTH,
                                Special::AeUpper => UPPER_AE_WIDTH,
                                Special::OeUpper => UPPER_OE_WIDTH,
                                _ => char_width(s[x]),
                            };
                        }
                        while p < s.len() && is_white(s[p]) {
                            p += 1;
                        }
                        while p < s.len() && self.brace_level > 0 && s[p] != b'\\' {
                            match s[p] {
                                b'}' => self.brace_level -= 1,
                                b'{' => self.brace_level += 1,
                                c => w += char_width(c),
                            }
                            p += 1;
                        }
                    }
                    p -= 1;
                } else {
                    w += char_width(b'{');
                }
            } else if s[p] == b'}' {
                self.decr_brace_level(s);
                w += char_width(b'}');
            } else {
                w += char_width(s[p]);
            }
            p += 1;
        }
        self.check_brace_level(s);
        w
    }
}

/// `text.length$`.
fn text_length(s: &[u8]) -> i32 {
    let mut num = 0i32;
    let mut level = 0i32;
    let mut p = 0usize;
    while p < s.len() {
        p += 1;
        match s[p - 1] {
            b'{' => {
                level += 1;
                if level == 1 && p < s.len() && s[p] == b'\\' {
                    p += 1;
                    while p < s.len() && level > 0 {
                        match s[p] {
                            b'}' => level -= 1,
                            b'{' => level += 1,
                            _ => {}
                        }
                        p += 1;
                    }
                    num += 1;
                }
            }
            b'}' => {
                if level > 0 {
                    level -= 1;
                }
            }
            _ => num += 1,
        }
    }
    num
}
