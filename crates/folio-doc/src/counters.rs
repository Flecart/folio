//! Counters (SPEC §5.4): native integer counters with LaTeX's reset hierarchy
//! (`\newcounter{x}[parent]`, `\counterwithin`, `\numberwithin`) and `\thex`
//! formatting, which users may redefine.

use std::collections::BTreeMap;
use std::sync::Arc;

/// A `\thex` template: a sequence of literal text and counter formats.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FmtPart {
    /// Literal text.
    Lit(String),
    /// `\arabic{c}` etc.: style and counter.
    Num(NumStyle, String),
    /// `\thec`: the full representation of another counter.
    The(String),
    /// `\ifnum\c@c>\z@ \thec.\fi`: the parent's representation and a period, only
    /// while the parent is positive (book/report `\thefigure`, `\thetable`,
    /// `\theequation` before the first `\chapter`).
    TheIf(String),
}

/// Number styles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumStyle {
    /// `\arabic`
    Arabic,
    /// `\roman`
    Roman,
    /// `\Roman`
    RomanUpper,
    /// `\alph`
    Alph,
    /// `\Alph`
    AlphUpper,
    /// `\fnsymbol`
    FnSymbol,
}

impl NumStyle {
    /// The style for a command name.
    pub fn from_command(s: &str) -> Option<NumStyle> {
        Some(match s {
            "arabic" => NumStyle::Arabic,
            "roman" => NumStyle::Roman,
            "Roman" => NumStyle::RomanUpper,
            "alph" => NumStyle::Alph,
            "Alph" => NumStyle::AlphUpper,
            "fnsymbol" => NumStyle::FnSymbol,
            _ => return None,
        })
    }

    /// Formats `n` (LaTeX prints nothing for out-of-range `\alph`).
    pub fn format(self, n: i64) -> String {
        match self {
            NumStyle::Arabic => n.to_string(),
            NumStyle::Roman => roman(n),
            NumStyle::RomanUpper => roman(n).to_uppercase(),
            NumStyle::Alph => alph(n),
            NumStyle::AlphUpper => alph(n).to_uppercase(),
            NumStyle::FnSymbol => fnsymbol(n),
        }
    }
}

/// Lowercase roman numeral (TeX's `\romannumeral`; empty for n ≤ 0).
pub fn roman(mut n: i64) -> String {
    const T: [(i64, &str); 13] = [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    let mut s = String::new();
    if n <= 0 {
        return s;
    }
    for (v, r) in T {
        while n >= v {
            s.push_str(r);
            n -= v;
        }
    }
    s
}

fn alph(n: i64) -> String {
    if (1..=26).contains(&n) {
        char::from(b'a' + (n - 1) as u8).to_string()
    } else {
        String::new()
    }
}

fn fnsymbol(n: i64) -> String {
    match n {
        1 => "*",
        2 => "\u{2020}",
        3 => "\u{2021}",
        4 => "\u{a7}",
        5 => "\u{b6}",
        6 => "\u{2016}",
        7 => "**",
        8 => "\u{2020}\u{2020}",
        9 => "\u{2021}\u{2021}",
        _ => "",
    }
    .to_string()
}

#[derive(Clone, Debug)]
struct Counter {
    value: i64,
    parent: Option<String>,
    format: Vec<FmtPart>,
}

/// The counter registry. Its tables are shared copy-on-write: the sub-builders of
/// labels and index entries take a copy per snippet.
#[derive(Clone, Debug, Default)]
pub struct Counters {
    map: Arc<BTreeMap<String, Counter>>,
    /// aliascnt's `\newaliascnt{alias}{counter}`: names that stand for another counter.
    aliases: Arc<BTreeMap<String, String>>,
    /// A counter was looked up or defined since [`Counters::reset_read`].
    read: std::cell::Cell<bool>,
}

impl Counters {
    /// The counters of the LaTeX kernel and the `article` class.
    pub fn article() -> Counters {
        let mut c = Counters::default();
        for (name, parent) in [
            ("part", None),
            ("section", None),
            ("subsection", Some("section")),
            ("subsubsection", Some("subsection")),
            ("paragraph", Some("subsubsection")),
            ("subparagraph", Some("paragraph")),
            ("page", None),
            ("equation", None),
            ("figure", None),
            ("table", None),
            ("footnote", None),
            ("mpfootnote", None),
            ("enumi", None),
            ("enumii", Some("enumi")),
            ("enumiii", Some("enumii")),
            ("enumiv", Some("enumiii")),
            ("secnumdepth", None),
            ("tocdepth", None),
            ("topnumber", None),
            ("bottomnumber", None),
            ("totalnumber", None),
            ("dbltopnumber", None),
            ("lstlisting", None),
        ] {
            c.new_counter(name, parent);
        }
        c.set_format(
            "part",
            vec![FmtPart::Num(NumStyle::RomanUpper, "part".into())],
        );
        c.set_format(
            "subsection",
            vec![
                FmtPart::The("section".into()),
                FmtPart::Lit(".".into()),
                FmtPart::Num(NumStyle::Arabic, "subsection".into()),
            ],
        );
        c.set_format(
            "subsubsection",
            vec![
                FmtPart::The("subsection".into()),
                FmtPart::Lit(".".into()),
                FmtPart::Num(NumStyle::Arabic, "subsubsection".into()),
            ],
        );
        c.set_format(
            "paragraph",
            vec![
                FmtPart::The("subsubsection".into()),
                FmtPart::Lit(".".into()),
                FmtPart::Num(NumStyle::Arabic, "paragraph".into()),
            ],
        );
        c.set_format(
            "subparagraph",
            vec![
                FmtPart::The("paragraph".into()),
                FmtPart::Lit(".".into()),
                FmtPart::Num(NumStyle::Arabic, "subparagraph".into()),
            ],
        );
        c.set_format(
            "enumii",
            vec![FmtPart::Num(NumStyle::Alph, "enumii".into())],
        );
        c.set_format(
            "enumiii",
            vec![FmtPart::Num(NumStyle::Roman, "enumiii".into())],
        );
        c.set_format(
            "enumiv",
            vec![FmtPart::Num(NumStyle::AlphUpper, "enumiv".into())],
        );
        c.set_format(
            "mpfootnote",
            vec![FmtPart::Num(NumStyle::Alph, "mpfootnote".into())],
        );
        c.set("secnumdepth", 3);
        c.set("tocdepth", 3);
        c.set("topnumber", 2);
        c.set("bottomnumber", 1);
        c.set("totalnumber", 3);
        c.set("dbltopnumber", 2);
        c
    }

    /// The counters of `report` and `book` (chapters; sections within chapters).
    pub fn report() -> Counters {
        let mut c = Counters::article();
        c.new_counter("chapter", None);
        c.within("section", "chapter");
        for n in ["equation", "figure", "table"] {
            c.within(n, "chapter");
            // keep: `\ifnum \c@chapter>\z@ \thechapter.\fi \@arabic\c@figure`
            c.set_format(
                n,
                vec![
                    FmtPart::TheIf("chapter".into()),
                    FmtPart::Num(NumStyle::Arabic, n.into()),
                ],
            );
        }
        // keep: \@addtoreset{footnote}{chapter}: reset only, \thefootnote stays arabic
        c.reset_with("footnote", "chapter");
        c.set("secnumdepth", 2);
        c.set("tocdepth", 2);
        c
    }

    /// aliascnt's `\newaliascnt{alias}{counter}` (SPEC §5.4): `alias` is `counter`
    /// (its value, reset and `\the`).
    pub fn alias(&mut self, alias: &str, counter: &str) {
        self.read.set(true);
        let target = self.key(counter).to_string();
        if target != alias {
            Arc::make_mut(&mut self.map).remove(alias);
            Arc::make_mut(&mut self.aliases).insert(alias.to_string(), target);
        }
    }

    /// Forgets the reads so far ([`Counters::was_read`]).
    pub fn reset_read(&self) {
        self.read.set(false);
    }

    /// Whether a counter was looked up or defined since [`Counters::reset_read`].
    pub fn was_read(&self) -> bool {
        self.read.get()
    }

    /// The counter a name stands for (itself, or its alias's target).
    fn key<'a>(&'a self, name: &'a str) -> &'a str {
        self.read.set(true);
        self.aliases.get(name).map_or(name, String::as_str)
    }

    /// `\newcounter{name}[parent]`: value 0, `\thename` = `\arabic{name}`.
    pub fn new_counter(&mut self, name: &str, parent: Option<&str>) {
        self.read.set(true);
        if self.aliases.contains_key(name) {
            Arc::make_mut(&mut self.aliases).remove(name);
        }
        Arc::make_mut(&mut self.map).insert(
            name.to_string(),
            Counter {
                value: 0,
                parent: parent.map(str::to_string),
                format: vec![FmtPart::Num(NumStyle::Arabic, name.to_string())],
            },
        );
    }

    /// `true` if the counter exists.
    pub fn exists(&self, name: &str) -> bool {
        self.map.contains_key(self.key(name))
    }

    /// `\counterwithin{name}{parent}`: reset with `parent`, `\thename` = `\theparent.\arabic{name}`.
    pub fn within(&mut self, name: &str, parent: &str) {
        if !self.exists(name) {
            self.new_counter(name, None);
        }
        let name = self.key(name).to_string();
        if let Some(c) = Arc::make_mut(&mut self.map).get_mut(&name) {
            c.parent = Some(parent.to_string());
            c.format = vec![
                FmtPart::The(parent.to_string()),
                FmtPart::Lit(".".into()),
                FmtPart::Num(NumStyle::Arabic, name.to_string()),
            ];
        }
    }

    /// `\@addtoreset{name}{parent}`: reset with `parent`, format unchanged.
    pub fn reset_with(&mut self, name: &str, parent: &str) {
        let name = self.key(name).to_string();
        if let Some(c) = Arc::make_mut(&mut self.map).get_mut(&name) {
            c.parent = Some(parent.to_string());
        }
    }

    /// Sets the `\thename` template.
    pub fn set_format(&mut self, name: &str, format: Vec<FmtPart>) {
        let name = self.key(name).to_string();
        if let Some(c) = Arc::make_mut(&mut self.map).get_mut(&name) {
            c.format = format;
        }
    }

    /// The `\thex` template of a counter.
    pub fn format_of(&self, name: &str) -> Option<&[FmtPart]> {
        self.map.get(self.key(name)).map(|c| c.format.as_slice())
    }

    /// The value (0 for an unknown counter).
    pub fn get(&self, name: &str) -> i64 {
        self.map.get(self.key(name)).map_or(0, |c| c.value)
    }

    /// `\setcounter`.
    pub fn set(&mut self, name: &str, v: i64) {
        let name = self.key(name).to_string();
        if let Some(c) = Arc::make_mut(&mut self.map).get_mut(&name) {
            c.value = v;
        }
    }

    /// `\addtocounter`.
    pub fn add(&mut self, name: &str, v: i64) {
        let name = self.key(name).to_string();
        if let Some(c) = Arc::make_mut(&mut self.map).get_mut(&name) {
            c.value += v;
        }
    }

    /// `\stepcounter`: increments and resets all descendants (§5.4).
    pub fn step(&mut self, name: &str) {
        if !self.exists(name) {
            return;
        }
        let name = self.key(name).to_string();
        self.add(&name, 1);
        self.reset_children(&name, 0);
    }

    fn reset_children(&mut self, name: &str, depth: u32) {
        if depth > 32 {
            return;
        }
        let kids: Vec<String> = self
            .map
            .iter()
            .filter(|(_, c)| c.parent.as_deref() == Some(name))
            .map(|(k, _)| k.clone())
            .collect();
        for k in kids {
            self.set(&k, 0);
            self.reset_children(&k, depth + 1);
        }
    }

    /// `\thename` (§5.4).
    pub fn the(&self, name: &str) -> String {
        self.the_depth(name, 0)
    }

    fn the_depth(&self, name: &str, depth: u32) -> String {
        let Some(c) = self.map.get(self.key(name)) else {
            return String::new();
        };
        if depth > 16 {
            return c.value.to_string();
        }
        let mut s = String::new();
        for p in &c.format {
            match p {
                FmtPart::Lit(t) => s.push_str(t),
                FmtPart::Num(st, n) => s.push_str(&st.format(self.get(n))),
                FmtPart::The(n) => s.push_str(&self.the_depth(n, depth + 1)),
                FmtPart::TheIf(n) => {
                    if self.get(n) > 0 {
                        s.push_str(&self.the_depth(n, depth + 1));
                        s.push('.');
                    }
                }
            }
        }
        s
    }

    /// The parent counter.
    pub fn parent(&self, name: &str) -> Option<&str> {
        self.map
            .get(self.key(name))
            .and_then(|c| c.parent.as_deref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s5_4_reset_hierarchy() {
        let mut c = Counters::article();
        c.step("section");
        c.step("subsection");
        c.step("subsection");
        assert_eq!(c.the("subsection"), "1.2");
        c.step("section");
        assert_eq!(c.get("subsection"), 0);
        c.step("subsection");
        assert_eq!(c.the("subsection"), "2.1");
    }

    #[test]
    fn s5_4_figure_number_before_the_first_chapter() {
        // keep: book/report: `\ifnum\c@chapter>\z@ \thechapter.\fi`
        let mut c = Counters::report();
        c.step("figure");
        assert_eq!(c.the("figure"), "1");
        c.step("chapter");
        c.step("equation");
        assert_eq!(c.the("equation"), "1.1");
    }

    #[test]
    fn s5_4_within_and_formats() {
        let mut c = Counters::report();
        c.step("chapter");
        c.step("figure");
        assert_eq!(c.the("figure"), "1.1");
        c.step("chapter");
        assert_eq!(c.the("figure"), "2.0");
        c.new_counter("theorem", Some("section"));
        c.within("theorem", "section");
        c.step("section");
        c.step("theorem");
        assert_eq!(c.the("theorem"), "2.1.1");
        assert_eq!(NumStyle::Roman.format(2026), "mmxxvi");
        assert_eq!(NumStyle::AlphUpper.format(3), "C");
        assert_eq!(NumStyle::FnSymbol.format(2), "\u{2020}");
    }
}
