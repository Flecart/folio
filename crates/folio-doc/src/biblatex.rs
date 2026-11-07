//! biblatex bibliographies from the document's own `.bbl` (SPEC §7.1, D-211): biber
//! (or biblatex's BibTeX backend) writes the entries as data (`\entry`, `\name`,
//! `\list`, `\field`, `\verb`), and biblatex's styles format them in TeX. folio has
//! no biber and does not run biblatex's style code: it reads the entries of the
//! `.bbl` and writes them as a `thebibliography` in the layout of biblatex's
//! `standard` drivers (numeric labels, or `labelalpha` with the alphabetic styles),
//! which the rest of the bibliography stage typesets like any `.bbl`.
//!
//! Not owned here: finding the `.bbl` and splicing it (`bib.rs::prepare_job`), the
//! `\printbibliography` request (`build/bib.rs`).

use std::collections::BTreeMap;

/// One `\entry` of the `.bbl`.
#[derive(Debug, Default)]
struct Entry {
    key: String,
    kind: String,
    names: BTreeMap<String, Vec<Name>>,
    lists: BTreeMap<String, Vec<String>>,
    fields: BTreeMap<String, String>,
    verbs: BTreeMap<String, String>,
}

/// A name of a `\name` list.
#[derive(Debug, Default)]
struct Name {
    family: String,
    given: String,
    giveni: String,
    prefix: String,
    suffix: String,
}

/// The options of `\usepackage[..]{biblatex}` that change the entries' text.
#[derive(Debug)]
pub(crate) struct Options {
    /// `giveninits` (`firstinits`): initials instead of given names.
    pub giveninits: bool,
    /// `maxbibnames` (`maxnames`): longer name lists are cut to `minbibnames` + "et al."
    pub maxnames: usize,
    /// `minbibnames` (`minnames`).
    pub minnames: usize,
    /// `doi`, `url`, `isbn`, `eprint` (all true by default).
    pub doi: bool,
    /// See [`Options::doi`].
    pub url: bool,
    /// See [`Options::doi`].
    pub isbn: bool,
    /// See [`Options::doi`].
    pub eprint: bool,
    /// The style (`style=`/`bibstyle=`): `alphabetic` styles label with `labelalpha`.
    pub style: String,
}

impl Options {
    /// From the package options (`key=value` strings).
    pub(crate) fn from_package(opts: &[String]) -> Options {
        let mut o = Options {
            giveninits: false,
            maxnames: 3,
            minnames: 1,
            doi: true,
            url: true,
            isbn: true,
            eprint: true,
            style: "numeric".into(),
        };
        let flag = |v: &str| !matches!(v.trim(), "false");
        for opt in opts.iter().flat_map(|s| s.split(',')) {
            let (k, v) = opt.split_once('=').unwrap_or((opt, "true"));
            let v = v.trim();
            match k.trim() {
                "giveninits" | "firstinits" => o.giveninits = flag(v),
                "maxbibnames" | "maxnames" => o.maxnames = v.parse().unwrap_or(o.maxnames),
                "minbibnames" | "minnames" => o.minnames = v.parse().unwrap_or(o.minnames),
                "doi" => o.doi = flag(v),
                "url" => o.url = flag(v),
                "isbn" => o.isbn = flag(v),
                "eprint" => o.eprint = flag(v),
                "style" | "bibstyle" => o.style = v.to_string(),
                _ => {}
            }
        }
        o
    }
}

/// Is `bbl` a biblatex `.bbl` (biber's or the BibTeX backend's)?
pub(crate) fn is_biblatex_bbl(bbl: &str) -> bool {
    bbl.lines()
        .take(8)
        .any(|l| l.contains("biblatex auxiliary file") || l.contains("biblatex bbl format"))
}

/// The entries of the `.bbl` as a `thebibliography` environment.
pub(crate) fn to_thebibliography(bbl: &str, o: &Options) -> String {
    let entries = parse(bbl);
    let alpha = o.style.contains("alphabetic");
    let widest = if alpha {
        entries
            .iter()
            .map(label_alpha)
            .max_by_key(String::len)
            .unwrap_or_default()
    } else {
        entries.len().to_string()
    };
    let mut out = format!("\\begin{{thebibliography}}{{{widest}}}\n");
    for e in &entries {
        if alpha {
            out.push_str(&format!("\\bibitem[{}]{{{}}}\n", label_alpha(e), e.key));
        } else {
            out.push_str(&format!("\\bibitem{{{}}}\n", e.key));
        }
        out.push_str(&format_entry(e, o));
        out.push_str("\n\n");
    }
    out.push_str("\\end{thebibliography}\n");
    out
}

fn label_alpha(e: &Entry) -> String {
    let mut l = e.fields.get("labelalpha").cloned().unwrap_or_default();
    if let Some(x) = e.fields.get("extraalpha") {
        if let Ok(n) = x.trim().parse::<u8>() {
            if (1..=26).contains(&n) {
                l.push(char::from(b'a' + n - 1));
            }
        }
    }
    l
}

// ------------------------------------------------------------------ parsing

/// The braced group at the start of `s` (after spaces): its contents and the rest.
fn group(s: &str) -> Option<(&str, &str)> {
    let s = s.trim_start();
    let rest = s.strip_prefix('{')?;
    let mut depth = 1usize;
    let mut esc = false;
    for (i, c) in rest.char_indices() {
        if esc {
            esc = false;
            continue;
        }
        match c {
            '\\' => esc = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&rest[..i], &rest[i + 1..]));
                }
            }
            _ => {}
        }
    }
    None
}

/// The groups of a list body (`{a}%\n{b}%`).
fn groups(mut s: &str) -> Vec<&str> {
    let mut v = Vec::new();
    loop {
        s = s.trim_start_matches(|c: char| c.is_whitespace() || c == '%');
        match group(s) {
            Some((g, rest)) => {
                v.push(g);
                s = rest;
            }
            None => return v,
        }
    }
}

fn parse_name(g: &str) -> Name {
    // {{hash=..}{family={..},familyi={..},given={..},giveni={..}}}
    let inner = groups(g);
    let body = inner.last().copied().unwrap_or(g);
    let mut n = Name::default();
    let mut s = body;
    loop {
        s = s.trim_start_matches(|c: char| c.is_whitespace() || c == ',' || c == '%');
        let Some(eq) = s.find('=') else { break };
        let key = s[..eq].trim().to_string();
        let Some((val, rest)) = group(&s[eq + 1..]) else {
            break;
        };
        match key.as_str() {
            "family" => n.family = val.to_string(),
            "given" => n.given = val.to_string(),
            "giveni" => n.giveni = val.to_string(),
            "prefix" => n.prefix = val.to_string(),
            "suffix" => n.suffix = val.to_string(),
            _ => {}
        }
        s = rest;
    }
    n
}

fn parse(bbl: &str) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut rest = bbl;
    while let Some(i) = rest.find("\\entry{") {
        rest = &rest[i + "\\entry".len()..];
        let end = rest.find("\\endentry").unwrap_or(rest.len());
        let body = &rest[..end];
        rest = &rest[end..];
        let Some((key, b)) = group(body) else {
            continue;
        };
        let Some((kind, b)) = group(b) else { continue };
        let mut e = Entry {
            key: key.to_string(),
            kind: kind.to_string(),
            ..Entry::default()
        };
        let b = group(b).map_or(b, |(_, r)| r);
        let mut s = b;
        while let Some(j) = s.find('\\') {
            s = &s[j + 1..];
            let cmd: String = s.chars().take_while(char::is_ascii_alphabetic).collect();
            s = &s[cmd.len()..];
            match cmd.as_str() {
                "name" | "list" => {
                    let Some((field, r)) = group(s) else { break };
                    let Some((_count, r)) = group(r) else { break };
                    // `\name{field}{count}{options}{items}`, `\list{field}{count}{items}`
                    let r = if cmd == "name" {
                        let Some((_opts, r)) = group(r) else { break };
                        r
                    } else {
                        r
                    };
                    let Some((items, r)) = group(r) else { break };
                    if cmd == "name" {
                        e.names.insert(
                            field.to_string(),
                            groups(items).into_iter().map(parse_name).collect(),
                        );
                    } else {
                        e.lists.insert(
                            field.to_string(),
                            groups(items).into_iter().map(str::to_string).collect(),
                        );
                    }
                    s = r;
                }
                "field" | "strng" => {
                    let Some((field, r)) = group(s) else { break };
                    let Some((val, r)) = group(r) else { break };
                    if cmd == "field" {
                        e.fields.insert(field.to_string(), val.to_string());
                    }
                    s = r;
                }
                "verb" => {
                    let Some((field, r)) = group(s) else { break };
                    let stop = r.find("\\endverb").unwrap_or(r.len());
                    let val = r[..stop]
                        .lines()
                        .map(|l| l.trim().strip_prefix("\\verb").unwrap_or(l.trim()).trim())
                        .collect::<String>();
                    e.verbs.insert(field.to_string(), val);
                    s = &r[stop..];
                }
                _ => {}
            }
        }
        // an entry may be listed again in a later `\datalist` of the refsection
        if seen.insert(e.key.clone()) {
            out.push(e);
        }
    }
    out
}

// ------------------------------------------------------------------ formatting

/// biblatex's helper macros in field values, as text (a control word eats the spaces
/// after it, as TeX reads it).
fn clean(s: &str) -> String {
    const MACROS: [(&str, &str); 13] = [
        ("bibrangedash", "--"),
        ("bibinithyphendelim", ".-"),
        ("bibinitperiod", "."),
        ("bibinitdelim", "~"),
        ("bibnamedelima", " "),
        ("bibnamedelimb", " "),
        ("bibnamedelimc", " "),
        ("bibnamedelimd", " "),
        ("bibnamedelimi", " "),
        ("bibrangessep", ", "),
        ("bibdatedash", "--"),
        ("bibdaterangesep", "--"),
        ("bibnamedelim", " "),
    ];
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('\\') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let word: String = after
            .chars()
            .take_while(char::is_ascii_alphabetic)
            .collect();
        if let Some((_, rep)) = MACROS.iter().find(|(m, _)| *m == word) {
            out.push_str(rep);
            rest = after[word.len()..].trim_start_matches(' ');
        } else {
            out.push('\\');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn person(n: &Name, o: &Options) -> String {
    let given = if o.giveninits { &n.giveni } else { &n.given };
    let mut s = String::new();
    for part in [given.as_str(), n.prefix.as_str(), n.family.as_str()] {
        if part.is_empty() {
            continue;
        }
        if !s.is_empty() {
            s.push(' ');
        }
        s.push_str(clean(part).trim());
    }
    if !n.suffix.is_empty() {
        s.push_str(", ");
        s.push_str(&clean(&n.suffix));
    }
    s
}

/// A name list: `A`, `A and B`, `A, B, and C`, cut to `minnames` + "et al." when longer
/// than `maxnames`.
fn names(v: &[Name], o: &Options) -> String {
    let (shown, etal) = if v.len() > o.maxnames {
        (&v[..o.minnames.clamp(1, v.len())], true)
    } else {
        (v, false)
    };
    let p: Vec<String> = shown.iter().map(|n| person(n, o)).collect();
    let mut s = match p.len() {
        0 => String::new(),
        1 => p[0].clone(),
        2 if !etal => format!("{} and {}", p[0], p[1]),
        _ if etal => p.join(", "),
        n => format!("{}, and {}", p[..n - 1].join(", "), p[n - 1]),
    };
    if etal {
        s.push_str(" et al.");
    }
    s
}

fn list(e: &Entry, k: &str) -> Option<String> {
    let v = e.lists.get(k)?;
    (!v.is_empty()).then(|| v.iter().map(|x| clean(x)).collect::<Vec<_>>().join(" and "))
}

fn field(e: &Entry, k: &str) -> Option<String> {
    e.fields.get(k).map(|v| clean(v)).filter(|v| !v.is_empty())
}

/// `4` → `4th`, `2` → `2nd` (biblatex's `\mkbibordinal` in English).
fn ordinal(v: &str) -> String {
    match v.trim().parse::<u32>() {
        Ok(n) => {
            let suf = match (n % 10, n % 100) {
                (1, x) if x != 11 => "st",
                (2, x) if x != 12 => "nd",
                (3, x) if x != 13 => "rd",
                _ => "th",
            };
            format!("{n}{suf}")
        }
        Err(_) => v.to_string(),
    }
}

/// `pp. 11--15` for a range, the bare value for a single page.
fn pages(p: &str) -> String {
    if p.contains("--") || p.contains(',') || p.contains('-') {
        format!("pp.~{p}")
    } else {
        format!("p.~{p}")
    }
}

/// The units of an entry, joined by `. ` (biblatex's `\newunit`).
struct Units(Vec<String>);

impl Units {
    fn add(&mut self, s: Option<String>) {
        if let Some(s) = s.filter(|s| !s.trim().is_empty()) {
            self.0.push(s);
        }
    }
    fn text(self) -> String {
        let mut out = String::new();
        for u in self.0 {
            if !out.is_empty() {
                let ends = out.trim_end().chars().last();
                if !matches!(ends, Some('.' | '?' | '!')) {
                    out.push('.');
                }
                out.push(' ');
            }
            out.push_str(&u);
        }
        if !out.is_empty() && !out.trim_end().ends_with(['.', '?', '!']) {
            out.push('.');
        }
        out
    }
}

fn format_entry(e: &Entry, o: &Options) -> String {
    let mut u = Units(Vec::new());
    let author = e
        .names
        .get("author")
        .or_else(|| e.names.get("editor"))
        .map(|v| names(v, o));
    u.add(author);
    let title = field(e, "title");
    let year = field(e, "year").or_else(|| field(e, "date"));
    let publisher = {
        let loc = list(e, "location");
        let pubr = list(e, "publisher")
            .or_else(|| list(e, "institution"))
            .or_else(|| list(e, "organization"));
        let mut s = match (loc, pubr) {
            (Some(l), Some(p)) => format!("{l}: {p}"),
            (Some(l), None) => l,
            (None, Some(p)) => p,
            (None, None) => String::new(),
        };
        if let Some(y) = &year {
            if !s.is_empty() {
                s.push_str(", ");
            }
            s.push_str(y);
        }
        s
    };
    let series_vol = |u: &mut Units| {
        u.add(field(e, "volume").map(|v| format!("Vol.~{v}")));
        u.add(field(e, "series"));
    };
    match e.kind.as_str() {
        "article" => {
            u.add(title.map(|t| format!("``{t}''")));
            let mut j = field(e, "journaltitle")
                .or_else(|| field(e, "journal"))
                .map(|t| format!("In: \\emph{{{t}}}"))
                .unwrap_or_default();
            if let Some(s) = field(e, "series") {
                let s = if s.trim().chars().all(|c| c.is_ascii_digit()) {
                    format!("{} ser.", ordinal(&s))
                } else {
                    s
                };
                j.push_str(&format!(". {s}"));
            }
            if let Some(v) = field(e, "volume") {
                j.push(' ');
                j.push_str(&v);
                if let Some(n) = field(e, "number") {
                    j.push('.');
                    j.push_str(&n);
                }
            }
            if let Some(y) = &year {
                j.push_str(&format!(" ({y})"));
            }
            if let Some(p) = field(e, "pages") {
                j.push_str(", ");
                j.push_str(&pages(&p));
            }
            u.add(Some(j));
        }
        "book" | "mvbook" | "collection" | "proceedings" | "manual" => {
            u.add(title.map(|t| format!("\\emph{{{t}}}")));
            u.add(field(e, "edition").map(|v| format!("{} ed", ordinal(&v))));
            series_vol(&mut u);
            u.add(Some(publisher));
        }
        "inbook" | "incollection" | "inproceedings" | "bookinbook" => {
            u.add(title.map(|t| format!("``{t}''")));
            u.add(field(e, "booktitle").map(|t| format!("In: \\emph{{{t}}}")));
            if e.names.contains_key("author") {
                u.add(
                    e.names
                        .get("editor")
                        .map(|v| format!("Ed. by {}", names(v, o))),
                );
            }
            series_vol(&mut u);
            let mut p = publisher;
            if let Some(pg) = field(e, "pages") {
                if !p.is_empty() {
                    p.push_str(", ");
                }
                p.push_str(&pages(&pg));
            }
            u.add(Some(p));
        }
        "thesis" | "phdthesis" | "mastersthesis" => {
            u.add(title.map(|t| format!("``{t}''")));
            u.add(field(e, "type").map(|t| match t.as_str() {
                "phdthesis" => "PhD thesis".into(),
                "mathesis" | "mastersthesis" => "MA thesis".into(),
                _ => t,
            }));
            u.add(Some(publisher));
        }
        "report" | "techreport" => {
            u.add(title.map(|t| format!("\\emph{{{t}}}")));
            let mut ty = field(e, "type").map_or_else(
                || "Tech. rep.".to_string(),
                |t| {
                    if t == "techreport" {
                        "Tech. rep.".into()
                    } else {
                        t
                    }
                },
            );
            if let Some(n) = field(e, "number") {
                ty.push(' ');
                ty.push_str(&n);
            }
            u.add(Some(ty));
            u.add(Some(publisher));
        }
        _ => {
            // misc, online, unpublished, ...
            u.add(title.map(|t| format!("\\emph{{{t}}}")));
            u.add(field(e, "howpublished"));
            u.add(Some(publisher));
        }
    }
    u.add(field(e, "note"));
    u.add(field(e, "addendum"));
    if o.isbn {
        u.add(field(e, "isbn").map(|v| format!("\\textsc{{isbn}}: {v}")));
    }
    if o.doi {
        u.add(
            e.verbs
                .get("doi")
                .map(|v| format!("\\textsc{{doi}}: \\url{{{v}}}")),
        );
    }
    if o.eprint {
        u.add(e.verbs.get("eprint").map(|v| {
            let t = field(e, "eprinttype").unwrap_or_default();
            let c = field(e, "eprintclass").map_or(String::new(), |c| format!(" [{c}]"));
            if t.eq_ignore_ascii_case("arxiv") {
                format!("arXiv: \\url{{{v}}}{c}")
            } else if t.is_empty() {
                v.clone()
            } else {
                format!("{t}: {v}{c}")
            }
        }));
    }
    if o.url {
        u.add(
            e.verbs
                .get("url")
                .map(|v| format!("\\textsc{{url}}: \\url{{{v}}}")),
        );
    }
    u.text()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BBL: &str = r"% $ biblatex auxiliary file $
% $ biblatex bbl format version 3.2 $
\refsection{0}
  \datalist[entry]{nyt/global//global/global}
    \entry{a1}{article}{}
      \name{author}{2}{}{%
        {{hash=1}{%
           family={Applegate},
           familyi={A\bibinitperiod},
           given={David\bibnamedelima L.},
           giveni={D\bibinitperiod\bibinitdelim L\bibinitperiod}}}%
        {{hash=2}{%
           family={Bixby},
           familyi={B\bibinitperiod},
           given={Robert},
           giveni={R\bibinitperiod}}}%
      }
      \field{journaltitle}{Operations Research Letters}
      \field{number}{1}
      \field{title}{Certification of a tour}
      \field{volume}{37}
      \field{year}{2009}
      \field{pages}{11\bibrangedash 15}
      \verb{doi}
      \verb 10.1016/j.orl
      \endverb
    \endentry
    \entry{b2}{book}{}
      \name{author}{1}{}{%
        {{hash=3}{family={Cox},given={David},giveni={D\bibinitperiod}}}%
      }
      \list{publisher}{1}{%
        {Springer}%
      }
      \field{edition}{4}
      \field{title}{Ideals}
      \field{year}{2015}
    \endentry
  \enddatalist
\endrefsection
";

    /// SPEC §7.1 (D-211): a biblatex `.bbl` becomes a `thebibliography` in the layout
    /// of biblatex's standard style, with its options.
    #[test]
    fn s7_1_biblatex_bbl_to_thebibliography() {
        assert!(is_biblatex_bbl(BBL));
        let o = Options::from_package(&["giveninits=true,doi=false".into()]);
        let t = to_thebibliography(BBL, &o);
        assert!(t.starts_with("\\begin{thebibliography}{2}"), "{t}");
        assert!(
            t.contains(
                "\\bibitem{a1}\nD.~L. Applegate and R. Bixby. ``Certification of a tour''. \
                 In: \\emph{Operations Research Letters} 37.1 (2009), pp.~11--15."
            ),
            "{t}"
        );
        assert!(
            t.contains("\\bibitem{b2}\nD. Cox. \\emph{Ideals}. 4th ed. Springer, 2015."),
            "{t}"
        );
        let o = Options::from_package(&[]);
        let t = to_thebibliography(BBL, &o);
        assert!(t.contains("David L. Applegate"), "{t}");
        assert!(t.contains("\\textsc{doi}: \\url{10.1016/j.orl}"), "{t}");
    }
}
