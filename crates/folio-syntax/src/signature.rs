//! xparse-style argument signatures (SPEC §3.2).
//!
//! Supported argument types:
//!
//! | spec | meaning |
//! |---|---|
//! | `m` | mandatory: a braced group or a single item (§3.4) |
//! | `o`, `O{d}` | optional `[..]` (default `d`) |
//! | `s` | optional star `*` |
//! | `t<c>` | optional token flag `c` |
//! | `r<ab>`, `R<ab>{d}` | required, delimited by `a`..`b` |
//! | `d<ab>`, `D<ab>{d}` | optional, delimited by `a`..`b` |
//! | `e{cs}`, `E{cs}{{d}..}` | embellishments: one argument per character |
//! | `g`, `G{d}` | optional braced group (legacy) |
//! | `v` | verbatim: `{..}` or `<c>..<c>` read raw (§2.5) |
//! | `b` | the environment body (environments only) |
//!
//! Prefixes `+` (long) and `!` (no space) are accepted; `>{..}` processors are skipped.

use std::fmt;

/// The kind of one argument.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ArgKind {
    /// `m`
    Mandatory,
    /// `o` / `O{default}`
    Optional {
        /// The default (`O{..}`), if any.
        default: Option<Default>,
    },
    /// `s`
    Star,
    /// `t<c>`
    Token(char),
    /// `r<ab>` / `R<ab>{d}` (required) and `d<ab>` / `D<ab>{d}` (optional).
    Delimited {
        /// Opening delimiter.
        open: char,
        /// Closing delimiter.
        close: char,
        /// `true` for `r`/`R`.
        required: bool,
        /// The default, if any.
        default: Option<Default>,
    },
    /// One character of `e{..}` / `E{..}{..}`.
    Embellishment {
        /// The embellishment character (e.g. `^`).
        ch: char,
        /// The default, if any.
        default: Option<Default>,
    },
    /// `g` / `G{default}`
    OptionalGroup {
        /// The default, if any.
        default: Option<Default>,
    },
    /// `v`
    Verbatim,
    /// `b`
    Body,
    /// A TeX delimited parameter (`\def\bal#1\eal{..}`, SPEC §4.1): the material up to
    /// the delimiter `delim` (a control word such as `\eal`, or characters such as `.`),
    /// at brace depth 0; the delimiter is consumed. `lead` is literal text before the
    /// parameter (`\def\x<#1|..`), skipped when present. Only `\def` creates it.
    Until {
        /// Literal text before the parameter (empty: none).
        lead: Box<str>,
        /// The delimiter after it.
        delim: Box<str>,
    },
}

/// The default value of an optional argument, as source text.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Default {
    /// The default text.
    pub text: Box<str>,
    /// Byte range of `text` within the signature string it was parsed from.
    pub range: (u32, u32),
}

/// One argument specification.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ArgSpec {
    /// What kind of argument.
    pub kind: ArgKind,
    /// `+` prefix (paragraph breaks allowed); informational.
    pub long: bool,
}

impl ArgSpec {
    /// `true` for the kinds that may be absent.
    pub fn is_optional(&self) -> bool {
        matches!(
            self.kind,
            ArgKind::Optional { .. }
                | ArgKind::Star
                | ArgKind::Token(_)
                | ArgKind::Delimited {
                    required: false,
                    ..
                }
                | ArgKind::Embellishment { .. }
                | ArgKind::OptionalGroup { .. }
        )
    }

    /// The default value, if the kind has one.
    pub fn default(&self) -> Option<&Default> {
        match &self.kind {
            ArgKind::Optional { default }
            | ArgKind::Delimited { default, .. }
            | ArgKind::Embellishment { default, .. }
            | ArgKind::OptionalGroup { default } => default.as_ref(),
            _ => None,
        }
    }
}

/// A full signature: the argument specs in order.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Default)]
pub struct Signature {
    /// The arguments, in order.
    pub args: Vec<ArgSpec>,
}

/// A signature parse error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SigError {
    /// Byte offset of the problem within the signature string.
    pub offset: usize,
    /// What is wrong.
    pub message: String,
}

impl fmt::Display for SigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (at offset {})", self.message, self.offset)
    }
}

struct SigParser<'a> {
    s: &'a str,
    pos: usize,
}

impl SigParser<'_> {
    fn peek(&self) -> Option<char> {
        self.s[self.pos..].chars().next()
    }
    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }
    fn skip_ws(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.pos += 1;
        }
    }
    fn err(&self, message: impl Into<String>) -> SigError {
        SigError {
            offset: self.pos,
            message: message.into(),
        }
    }
    /// A delimiter character: either a bare non-space char, or `{c}`.
    fn delim(&mut self) -> Result<char, SigError> {
        self.skip_ws();
        match self.bump() {
            Some('{') => {
                let c = self.bump().ok_or_else(|| self.err("missing delimiter"))?;
                if self.bump() != Some('}') {
                    return Err(self.err("expected `}` after delimiter"));
                }
                Ok(c)
            }
            Some(c) if !c.is_whitespace() => Ok(c),
            _ => Err(self.err("missing delimiter")),
        }
    }
    /// A braced group; returns its content and range.
    fn group(&mut self) -> Result<(String, (u32, u32)), SigError> {
        self.skip_ws();
        if self.bump() != Some('{') {
            return Err(self.err("expected `{`"));
        }
        let start = self.pos;
        let mut depth = 1;
        while let Some(c) = self.bump() {
            match c {
                '\\' => {
                    self.bump();
                }
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        let end = self.pos - 1;
                        return Ok((self.s[start..end].to_owned(), (start as u32, end as u32)));
                    }
                }
                _ => {}
            }
        }
        Err(SigError {
            offset: start,
            message: "unclosed `{` in signature".into(),
        })
    }
    fn default(&mut self) -> Result<Option<Default>, SigError> {
        let (text, range) = self.group()?;
        Ok(Some(Default {
            text: text.into(),
            range,
        }))
    }
}

/// Splits the content of an `E{..}{..}` defaults group into its brace groups.
fn split_groups(text: &str, base: u32) -> Vec<Default> {
    let mut out = Vec::new();
    let mut p = SigParser { s: text, pos: 0 };
    loop {
        p.skip_ws();
        if p.peek().is_none() {
            break;
        }
        match p.group() {
            Ok((t, (a, b))) => out.push(Default {
                text: t.into(),
                range: (base + a, base + b),
            }),
            Err(_) => break,
        }
    }
    out
}

impl Signature {
    /// The empty signature (no arguments).
    pub fn empty() -> Self {
        Signature::default()
    }

    /// `n` mandatory arguments, optionally with the first one optional with a default
    /// (the `\newcommand{\x}[n][default]` form).
    pub fn newcommand(n: usize, default: Option<Default>) -> Self {
        let mut default = default;
        let mut args = Vec::with_capacity(n);
        for i in 0..n {
            let kind = match default.take() {
                Some(d) if i == 0 => ArgKind::Optional { default: Some(d) },
                _ => ArgKind::Mandatory,
            };
            args.push(ArgSpec { kind, long: true });
        }
        Signature { args }
    }

    /// Parses xparse notation, e.g. `"s o m"`, `"O{10} m"`, `"r() e{^_}"`.
    pub fn parse(s: &str) -> Result<Signature, SigError> {
        let mut p = SigParser { s, pos: 0 };
        let mut args = Vec::new();
        loop {
            p.skip_ws();
            let Some(c) = p.bump() else { break };
            let mut long = false;
            let mut c = c;
            loop {
                match c {
                    '+' => long = true,
                    '!' => {}
                    '>' => {
                        p.group()?;
                    }
                    '=' => {
                        p.group()?;
                    }
                    _ => break,
                }
                p.skip_ws();
                c = p
                    .bump()
                    .ok_or_else(|| p.err("prefix without argument type"))?;
            }
            let push = |args: &mut Vec<ArgSpec>, kind| args.push(ArgSpec { kind, long });
            match c {
                'm' => push(&mut args, ArgKind::Mandatory),
                'o' => push(&mut args, ArgKind::Optional { default: None }),
                'O' => {
                    let d = p.default()?;
                    push(&mut args, ArgKind::Optional { default: d });
                }
                's' => push(&mut args, ArgKind::Star),
                't' => {
                    let ch = p.delim()?;
                    push(&mut args, ArgKind::Token(ch));
                }
                'r' | 'd' | 'R' | 'D' => {
                    let open = p.delim()?;
                    let close = p.delim()?;
                    let default = if c.is_ascii_uppercase() {
                        p.default()?
                    } else {
                        None
                    };
                    push(
                        &mut args,
                        ArgKind::Delimited {
                            open,
                            close,
                            required: c.eq_ignore_ascii_case(&'r'),
                            default,
                        },
                    );
                }
                'e' | 'E' => {
                    let (chars, _) = p.group()?;
                    let defaults = if c == 'E' {
                        let (t, (a, _)) = p.group()?;
                        split_groups(&t, a)
                    } else {
                        Vec::new()
                    };
                    let mut di = defaults.into_iter();
                    for ch in chars.chars().filter(|c| !c.is_whitespace()) {
                        push(
                            &mut args,
                            ArgKind::Embellishment {
                                ch,
                                default: di.next(),
                            },
                        );
                    }
                }
                'g' => push(&mut args, ArgKind::OptionalGroup { default: None }),
                'G' => {
                    let d = p.default()?;
                    push(&mut args, ArgKind::OptionalGroup { default: d });
                }
                'v' => push(&mut args, ArgKind::Verbatim),
                'b' => push(&mut args, ArgKind::Body),
                'l' | 'u' => {
                    return Err(SigError {
                        offset: p.pos - 1,
                        message: format!(
                            "argument type `{c}` (delimited by tokens) is not supported"
                        ),
                    })
                }
                other => {
                    return Err(SigError {
                        offset: p.pos - other.len_utf8(),
                        message: format!("unknown argument type `{other}`"),
                    })
                }
            }
        }
        Ok(Signature { args })
    }

    /// Number of arguments (`#1`..`#n` available in a body).
    pub fn len(&self) -> usize {
        self.args.len()
    }

    /// `true` if there are no arguments.
    pub fn is_empty(&self) -> bool {
        self.args.is_empty()
    }
}

fn write_default(f: &mut fmt::Formatter<'_>, d: Option<&Default>) -> fmt::Result {
    if let Some(d) = d {
        write!(f, "{{{}}}", d.text)?;
    }
    Ok(())
}

impl fmt::Display for Signature {
    /// Canonical xparse notation, one space between arguments. Consecutive
    /// embellishments are written as one `e{..}`/`E{..}{..}` group.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut i = 0;
        let mut first = true;
        while i < self.args.len() {
            if !first {
                f.write_str(" ")?;
            }
            first = false;
            let a = &self.args[i];
            if a.long {
                f.write_str("+")?;
            }
            match &a.kind {
                ArgKind::Mandatory => f.write_str("m")?,
                ArgKind::Optional { default: None } => f.write_str("o")?,
                ArgKind::Optional { default: Some(d) } => write!(f, "O{{{}}}", d.text)?,
                ArgKind::Star => f.write_str("s")?,
                ArgKind::Token(c) => write!(f, "t{c}")?,
                ArgKind::Delimited {
                    open,
                    close,
                    required,
                    default,
                } => {
                    let letter = match (required, default.is_some()) {
                        (true, false) => 'r',
                        (true, true) => 'R',
                        (false, false) => 'd',
                        (false, true) => 'D',
                    };
                    write!(f, "{letter}{open}{close}")?;
                    write_default(f, default.as_ref())?;
                }
                ArgKind::Embellishment { .. } => {
                    let mut j = i;
                    let mut chars = String::new();
                    let mut defaults = Vec::new();
                    while let Some(ArgSpec {
                        kind: ArgKind::Embellishment { ch, default },
                        ..
                    }) = self.args.get(j)
                    {
                        chars.push(*ch);
                        defaults.push(default.clone());
                        j += 1;
                    }
                    if defaults.iter().any(Option::is_some) {
                        write!(f, "E{{{chars}}}{{")?;
                        for d in &defaults {
                            write!(f, "{{{}}}", d.as_ref().map_or("", |d| &d.text))?;
                        }
                        f.write_str("}")?;
                    } else {
                        write!(f, "e{{{chars}}}")?;
                    }
                    i = j;
                    continue;
                }
                ArgKind::OptionalGroup { default: None } => f.write_str("g")?,
                ArgKind::OptionalGroup { default: Some(d) } => write!(f, "G{{{}}}", d.text)?,
                ArgKind::Verbatim => f.write_str("v")?,
                ArgKind::Body => f.write_str("b")?,
                ArgKind::Until { lead, delim } => write!(f, "u{{{lead}}}{{{delim}}}")?,
            }
            i += 1;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s3_2_parses_xparse_signatures() {
        let s = Signature::parse("s o m O{10} t+ r() D<>{x} e{^_} v").expect("valid");
        assert_eq!(s.len(), 10);
        assert_eq!(s.args[0].kind, ArgKind::Star);
        assert_eq!(s.args[1].kind, ArgKind::Optional { default: None });
        assert_eq!(s.args[3].default().map(|d| &*d.text), Some("10"));
        assert_eq!(s.args[4].kind, ArgKind::Token('+'));
        assert!(matches!(
            s.args[5].kind,
            ArgKind::Delimited {
                open: '(',
                close: ')',
                required: true,
                ..
            }
        ));
        assert!(matches!(
            s.args[7].kind,
            ArgKind::Embellishment { ch: '^', .. }
        ));
        assert!(matches!(
            s.args[8].kind,
            ArgKind::Embellishment { ch: '_', .. }
        ));
        assert_eq!(s.to_string(), "s o m O{10} t+ r() D<>{x} e{^_} v");
    }

    #[test]
    fn s3_2_compact_and_prefixed_forms() {
        let s = Signature::parse("som+m!o>{\\SplitList{;}}m").expect("valid");
        assert_eq!(s.to_string(), "s o m +m o m");
        let s = Signature::parse("E{^_}{{a}{b}}").expect("valid");
        assert_eq!(s.args[1].default().map(|d| &*d.text), Some("b"));
        assert_eq!(s.to_string(), "E{^_}{{a}{b}}");
        assert_eq!(Signature::parse(" ").expect("valid").len(), 0);
    }

    #[test]
    fn s3_2_rejects_bad_signatures() {
        assert!(Signature::parse("x").is_err());
        assert!(Signature::parse("O{").is_err());
        assert!(Signature::parse("r(").is_err());
        assert!(Signature::parse("u{.}").is_err());
        assert!(Signature::parse("+").is_err());
    }

    #[test]
    fn default_ranges_point_into_the_string() {
        let src = "m O{abc}";
        let s = Signature::parse(src).expect("valid");
        let d = s.args[1].default().expect("has default");
        assert_eq!(&src[d.range.0 as usize..d.range.1 as usize], "abc");
    }
}
