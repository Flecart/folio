//! Local copies of natively supported classes and packages (SPEC §5.8 "Local copies
//! of native classes", ADR-0017): a document that ships its own `amsbook.cls` gets the
//! definitions that differ from the distributed file.
//!
//! folio does not execute the file of a class or package it implements natively. A
//! modified copy in the document's directory (wisconsin's `amsbook.cls` with red
//! headings) is compared, definition by definition, with the distributed file of the
//! same name ([`differing_definitions`]); the differing top-level definitions are
//! spliced after the `\documentclass`/`\usepackage` by `packages/splice.rs`, where
//! ADR-0017's rule applies to them: a tracked kernel command (`\section` over
//! `\@startsection`, `\@seccntformat`, `\@makechapterhead`, ...) is read or warned
//! (`W0313`), a `\…name` text macro is followed, and every other differing definition is
//! reported as not followed (`\FolioNotFollowed`, `W0313`). Not here: the readers
//! (`build/redefs.rs`, `build.rs::native_table_definition`) and the splicing itself.

/// One top-level definition of a class or package file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Definition {
    /// The defined name without its backslash (`section`, `@makechapterhead`), or
    /// `env:<name>` for an environment.
    pub(crate) name: String,
    /// The definition's source text, as written.
    pub(crate) text: String,
    /// Inside a top-level conditional (`\if..` .. `\fi`): it holds only when that
    /// condition does.
    pub(crate) conditional: bool,
}

/// More differing definitions than this make a local copy another version of the file
/// (acmart.cls of another year), not a document's modification of it: none is applied,
/// one warning names the file.
pub(crate) const MAX_CHANGES: usize = 16;

/// What to do with a definition of a local copy that the distributed file lacks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Spliced: ADR-0017's rule (read, expanded or warned) applies.
    Apply(String),
    /// Not followed: one `W0313` names it.
    Warn(String),
}

/// The definitions of `local` (a document's copy of a native class or package) that
/// differ from those of `dist` (the distributed file), in file order: a definition
/// differs when the distributed file has no definition of that name with the same
/// text (comments and runs of white space aside). Scratch macros (`\@tempa`) are left
/// out.
pub(crate) fn differing_definitions(local: &str, dist: &str) -> Vec<Outcome> {
    let theirs = definitions(dist);
    let mut out = Vec::new();
    for d in definitions(local) {
        let norm = normalize(&d.text);
        if theirs
            .iter()
            .any(|t| t.name == d.name && normalize(&t.text) == norm)
        {
            continue;
        }
        if d.name.starts_with("@temp") || d.name.starts_with("reserved@") {
            continue;
        }
        let tracked = crate::build::redefs::family(&d.name).is_some();
        let text_macro = d.name.ends_with("name")
            && !d.name.starts_with("env:")
            && d.text.starts_with("\\def")
            && !d.text.contains('#');
        if (tracked || text_macro) && !d.conditional {
            out.push(Outcome::Apply(d.text));
        } else {
            out.push(Outcome::Warn(d.name));
        }
    }
    out
}

/// The source with comments removed and white space collapsed.
fn normalize(t: &str) -> String {
    let mut s = String::with_capacity(t.len());
    for line in t.lines() {
        s.push_str(strip_comment(line));
        s.push(' ');
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `line` up to an unescaped `%`.
fn strip_comment(line: &str) -> &str {
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'%' => return &line[..i],
            _ => i += 1,
        }
    }
    line
}

/// The definitions at brace depth 0 of a class or package text, with whether each is
/// inside a top-level conditional. The forms: `\def`/`\gdef`/`\edef`/`\xdef` (with
/// `\long`, `\global`, `\protected` prefixes), `\newcommand`/`\renewcommand`/
/// `\providecommand`/`\DeclareRobustCommand`, `\newenvironment`/`\renewenvironment`,
/// `\let`, `\@namedef`. Definitions inside groups (option code, hooks) are not read.
pub(crate) fn definitions(text: &str) -> Vec<Definition> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let (mut i, mut depth, mut cond) = (0usize, 0i32, 0i32);
    // the start of the current statement (its prefixes included)
    let mut start: Option<usize> = None;
    while i < b.len() {
        match b[i] {
            b'%' => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'{' => {
                depth += 1;
                i += 1;
            }
            b'}' => {
                depth -= 1;
                i += 1;
            }
            b'\\' if depth == 0 => {
                let (name, next) = control_sequence(text, i);
                match name {
                    "long" | "global" | "protected" | "outer" => {
                        start.get_or_insert(i);
                        i = next;
                        continue;
                    }
                    "newif" => {
                        // `\newif\ifx..`: a name, not a conditional
                        let j = skip_space(b, next);
                        i = control_sequence(text, j).1;
                    }
                    "fi" => {
                        cond = (cond - 1).max(0);
                        i = next;
                    }
                    n if n.starts_with("if") && n.len() > 2 => {
                        cond += 1;
                        i = next;
                    }
                    "def"
                    | "gdef"
                    | "edef"
                    | "xdef"
                    | "newcommand"
                    | "renewcommand"
                    | "providecommand"
                    | "DeclareRobustCommand"
                    | "newenvironment"
                    | "renewenvironment"
                    | "let"
                    | "@namedef" => {
                        let s = start.unwrap_or(i);
                        match definition_end(text, name, next) {
                            Some((dname, end)) => {
                                out.push(Definition {
                                    name: dname,
                                    text: text[s..end].to_string(),
                                    conditional: cond > 0,
                                });
                                i = end;
                            }
                            None => i = next,
                        }
                    }
                    _ => i = next,
                }
                start = None;
                continue;
            }
            b'\\' => i += 2,
            _ => i += 1,
        }
        if !matches!(b.get(i.wrapping_sub(1)), Some(b' ' | b'\n' | b'\t' | b'\r')) {
            start = None;
        }
    }
    out
}

/// The control sequence at `at` (a backslash): its name and the offset after it (a
/// control word also takes no space: the caller skips what it needs).
fn control_sequence(text: &str, at: usize) -> (&str, usize) {
    let b = text.as_bytes();
    let s = at + 1;
    let mut e = s;
    while e < b.len() && (b[e].is_ascii_alphabetic() || b[e] == b'@') {
        e += 1;
    }
    if e == s {
        // a control symbol
        let n = text[s..].chars().next().map_or(0, char::len_utf8);
        return (&text[s..s + n], s + n);
    }
    (&text[s..e], e)
}

fn skip_space(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\n' | b'\r') {
        i += 1;
    }
    i
}

/// The end of the balanced group starting at `at` (a `{`).
fn group_end(b: &[u8], at: usize) -> Option<usize> {
    if b.get(at) != Some(&b'{') {
        return None;
    }
    let (mut i, mut depth) = (at, 0i32);
    while i < b.len() {
        match b[i] {
            b'\\' => i += 1,
            b'%' => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// An optional `[..]` at `i` (after spaces): the offset after it.
fn skip_optional(b: &[u8], i: usize) -> usize {
    let j = skip_space(b, i);
    if b.get(j) != Some(&b'[') {
        return i;
    }
    let mut k = j;
    let mut depth = 0i32;
    while k < b.len() {
        match b[k] {
            b'{' => depth += 1,
            b'}' => depth -= 1,
            b']' if depth == 0 => return k + 1,
            _ => {}
        }
        k += 1;
    }
    i
}

/// The defined name (`\cs` or `{\cs}`/`{name}`) at `i`: the name and the offset after.
fn defined_name(text: &str, i: usize, env: bool) -> Option<(String, usize)> {
    let b = text.as_bytes();
    let j = skip_space(b, i);
    match b.get(j)? {
        b'\\' => {
            let (n, e) = control_sequence(text, j);
            Some((n.to_string(), e))
        }
        b'{' => {
            let e = group_end(b, j)?;
            let inner = text[j + 1..e - 1].trim();
            let n = inner.strip_prefix('\\').unwrap_or(inner);
            if n.is_empty() || (!env && inner == n) {
                return None;
            }
            Some((n.to_string(), e))
        }
        _ => None,
    }
}

/// The name a definition defines and where it ends, for the definer `cmd` whose name
/// ends at `i`.
fn definition_end(text: &str, cmd: &str, i: usize) -> Option<(String, usize)> {
    let b = text.as_bytes();
    match cmd {
        "def" | "gdef" | "edef" | "xdef" => {
            let (name, mut j) = defined_name(text, i, false)?;
            // the parameter text, up to the body's `{`
            while j < b.len() && b[j] != b'{' {
                if b[j] == b'\\' {
                    j += 1;
                }
                j += 1;
            }
            Some((name, group_end(b, j)?))
        }
        "newcommand" | "renewcommand" | "providecommand" | "DeclareRobustCommand" => {
            let mut j = skip_space(b, i);
            if b.get(j) == Some(&b'*') {
                j += 1;
            }
            let (name, j) = defined_name(text, j, false)?;
            let j = skip_optional(b, skip_optional(b, j));
            let j = skip_space(b, j);
            Some((name, group_end(b, j)?))
        }
        "newenvironment" | "renewenvironment" => {
            let mut j = skip_space(b, i);
            if b.get(j) == Some(&b'*') {
                j += 1;
            }
            let (name, j) = defined_name(text, j, true)?;
            let j = skip_optional(b, skip_optional(b, j));
            let j = group_end(b, skip_space(b, j))?;
            let j = group_end(b, skip_space(b, j))?;
            Some((format!("env:{name}"), j))
        }
        "@namedef" => {
            let (name, j) = defined_name(text, i, true)?;
            let mut j = j;
            while j < b.len() && b[j] != b'{' {
                j += 1;
            }
            Some((name, group_end(b, j)?))
        }
        "let" => {
            let (name, j) = defined_name(text, i, false)?;
            // `\let\csname x\endcsname..`: a computed name, not read
            if name == "csname" {
                return None;
            }
            let mut j = skip_space(b, j);
            if b.get(j) == Some(&b'=') {
                j = skip_space(b, j + 1);
            }
            let end = if b.get(j) == Some(&b'\\') {
                control_sequence(text, j).1
            } else {
                j + text[j..].chars().next().map_or(0, char::len_utf8)
            };
            Some((name, end))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC §5.8 "Local copies of native classes": the definitions of a file, their
    // names and whether a conditional holds them.
    #[test]
    fn s5_8_local_copy_definitions() {
        let t = "\\def\\a#1{x{#1}}% c\n\\newcommand*{\\b}[1][x]{y}\n\\let\\c=\\relax\n\
                 \\newif\\ifzz\n\\ifzz\\def\\d{1}\\fi\n\\long\\def\\e{2}\n\
                 \\newenvironment{f}{\\begingroup}{\\endgroup}\n\\DeclareOption{o}{\\def\\g{}}\n";
        let d = definitions(t);
        let names: Vec<(&str, bool)> = d.iter().map(|d| (d.name.as_str(), d.conditional)).collect();
        assert_eq!(
            names,
            [
                ("a", false),
                ("b", false),
                ("c", false),
                ("d", true),
                ("e", false),
                ("env:f", false)
            ]
        );
        assert_eq!(d[4].text, "\\long\\def\\e{2}");
    }

    // SPEC §5.8: a copy that colours its headings applies its `\section`; an untracked
    // command that differs is reported; identical and scratch definitions are not.
    #[test]
    fn s5_8_local_copy_differences() {
        let dist = "\\def\\section{\\@startsection{section}{1}\\z@{1pt}{2pt}{\\bfseries}}\n\
                    \\def\\subjclass#1{a}\n\\def\\keep{k}\n\\def\\@tempa{t}\n\
                    \\def\\emailaddrname{{\\itshape Email address}}\n";
        let local = "\\def\\section{\\@startsection{section}{1}\\z@{1pt}{2pt}%\n  {\\bfseries\\color{red}}}\n\
                     \\def\\subjclass#1{b}\n\\def\\keep{k}   \n\\def\\@tempa{u}\n\
                     \\def\\emailaddrname{{\\itshape E-mail address}}\n";
        let o = differing_definitions(local, dist);
        assert_eq!(o.len(), 3, "{o:?}");
        assert!(matches!(&o[0], Outcome::Apply(t) if t.contains("\\color{red}")));
        assert_eq!(o[1], Outcome::Warn("subjclass".into()));
        assert!(matches!(&o[2], Outcome::Apply(t) if t.contains("E-mail")));
    }

    // SPEC §5.8: the splicer puts a local copy's differing definitions after the
    // `\documentclass` of the native class, in a region named after the file; the
    // distributed file comes from the installed lookup, not the document's directory.
    #[test]
    fn s5_8_local_copy_spliced_after_the_class() {
        let base = std::env::temp_dir().join(format!("folio-localcopy-{}", std::process::id()));
        let (doc, dist) = (base.join("doc"), base.join("dist"));
        std::fs::create_dir_all(&doc).expect("tmp dir");
        std::fs::create_dir_all(&dist).expect("tmp dir");
        std::fs::write(
            dist.join("amsbook.cls"),
            "\\def\\section{\\@startsection{section}{1}\\z@{1pt}{2pt}{\\bfseries}}\n\\def\\x{1}\n",
        )
        .expect("write");
        std::fs::write(
            doc.join("amsbook.cls"),
            "\\def\\section{\\@startsection{section}{1}\\z@{1pt}{2pt}{\\bfseries\\color{red}}}\n\\def\\x{1}\n\\def\\subjclass{2}\n",
        )
        .expect("write");
        let none = |_: &str| None;
        let installed = |f: &str| Some(dist.join(f)).filter(|p| p.is_file());
        let (t, _, _) = super::super::splice::splice_packages_installed(
            "\\documentclass{amsbook}\n\\begin{document}",
            &crate::SearchDirs::single(&doc),
            &none,
            &installed,
            super::super::SpliceMode::All,
        );
        assert!(
            t.starts_with("\\documentclass{amsbook}")
                && t.contains("\\FolioPackage{amsbook.cls}{}%\n\\def\\section"),
            "{t}"
        );
        assert!(t.contains("\\color{red}") && t.contains("\\FolioNotFollowed{subjclass}"));
        assert!(
            !t.contains("\\def\\x"),
            "identical definitions are not spliced: {t}"
        );
        // no distributed file: the copy is ignored
        let missing = |_: &str| None;
        let (t, _, _) = super::super::splice::splice_packages_installed(
            "\\documentclass{amsbook}\n",
            &crate::SearchDirs::single(&doc),
            &none,
            &missing,
            super::super::SpliceMode::All,
        );
        assert!(!t.contains("FolioPackage"), "{t}");
        let _ = std::fs::remove_dir_all(&base);
    }
}
