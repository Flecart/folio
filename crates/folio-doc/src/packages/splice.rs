//! The class-author loader (SPEC §5.8): package and class files without a native
//! module are spliced into the source and executed in the class-author subset.

/// Which files the loader may execute (§5.8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpliceMode {
    /// Local files and kpathsea files without a native module.
    All,
    /// Only files in the document directories (`SearchDirs`).
    LocalOnly,
    /// None: every package without a module is ignored.
    None,
}

/// `true` if the text is unsafe to execute: unbalanced braces (ignoring comments and
/// `\{`, `\}`) or expl3 code.
fn unsafe_package_text(t: &str) -> bool {
    if t.contains("\\ExplSyntaxOn") || t.contains("\\ProvidesExplPackage") {
        return true;
    }
    let mut depth = 0i64;
    for line in t.lines() {
        let mut esc = false;
        for c in line.chars() {
            if esc {
                esc = false;
                continue;
            }
            match c {
                '\\' => esc = true,
                '%' => break,
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth < 0 {
                        return true;
                    }
                }
                _ => {}
            }
        }
    }
    depth != 0
}

/// A package or class file executed in the class-author subset (§5.8).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SplicedPackage {
    /// The package name (the file stem).
    pub name: String,
    /// Where the file was found.
    pub path: std::path::PathBuf,
    /// Found in the document directories (not through kpathsea).
    pub local: bool,
}

/// The defining code of native packages that documents ship renamed, modified copies
/// of, and the package (SPEC §5.8, D-086).
const NATIVE_COPIES: &[(&str, &str)] = &[("\\def\\wrapfigure{\\wrapfloat{figure}}", "wrapfig")];

/// The native package a package text is a renamed copy of, if it is one.
fn native_copy(body: &str) -> Option<&'static str> {
    NATIVE_COPIES
        .iter()
        .find(|(marker, _)| body.contains(marker))
        .map(|&(_, name)| name)
}

/// `true` if the §5.8 loader must not execute `name`: it is native (a package module,
/// class support or a signature file) or never executed
/// ([`folio_syntax::manifest::execute_policy`]).
pub fn is_native(name: &str) -> bool {
    folio_syntax::manifest::execute_policy(name) == folio_syntax::manifest::Execute::Never
}

/// Splices the package and class files that have no native module into the source,
/// at their `\usepackage`/`\RequirePackage`/`\documentclass` (SPEC §5.8).
///
/// Each such file is looked up in the document's directories (`dirs`), then with `find`
/// (kpathsea), as `<name>.sty` (`.cls` for a class), and inserted as
/// `\FolioPackage{name}{options}%` + line end + its text + `\FolioEndPackage{name}`.
/// The `\usepackage` keeps only the native names. A package is spliced at most once;
/// its own `\RequirePackage`s are spliced recursively. The text of a file ends at a
/// `\endinput` at the start of a line. In a class, `\LoadClass` becomes
/// `\documentclass`. Scanning stops at `\begin{document}`.
pub fn splice_packages(
    text: &str,
    dirs: &crate::SearchDirs,
    find: &dyn Fn(&str) -> Option<std::path::PathBuf>,
    mode: SpliceMode,
) -> (String, Vec<SplicedPackage>) {
    let (t, done, _) = splice_packages_mapped(text, dirs, find, mode);
    (t, done)
}

/// [`splice_packages`] with the segment table of the result (MAINTAINABILITY A2): the
/// package text maps back to the package files, so diagnostics in it name the package
/// file and its line.
pub fn splice_packages_mapped(
    text: &str,
    dirs: &crate::SearchDirs,
    find: &dyn Fn(&str) -> Option<std::path::PathBuf>,
    mode: SpliceMode,
) -> (String, Vec<SplicedPackage>, folio_diag::SpliceMap) {
    splice_packages_installed(text, dirs, find, find, mode)
}

/// [`splice_packages_mapped`] with `installed`, the lookup of the distributed file of a
/// name (not the document's directory): a local copy of a native class or package is
/// compared with it, and its differing definitions are spliced after the
/// `\documentclass`/`\usepackage` (SPEC §5.8 "Local copies of native classes",
/// `packages/localcopy.rs`).
pub fn splice_packages_installed(
    text: &str,
    dirs: &crate::SearchDirs,
    find: &dyn Fn(&str) -> Option<std::path::PathBuf>,
    installed: &dyn Fn(&str) -> Option<std::path::PathBuf>,
    mode: SpliceMode,
) -> (String, Vec<SplicedPackage>, folio_diag::SpliceMap) {
    let mut done = Vec::new();
    let mut budget = 8usize << 20;
    let cx = Splice {
        dirs,
        find,
        installed,
        mode,
        required: std::cell::RefCell::new(Vec::new()),
        preludes: std::cell::RefCell::new(Vec::new()),
    };
    let (out, map) = splice_rec(&cx, text, &mut done, 0, false, &mut budget);
    (out, done, map)
}

/// The fixed inputs of one splice.
struct Splice<'a> {
    dirs: &'a crate::SearchDirs,
    find: &'a dyn Fn(&str) -> Option<std::path::PathBuf>,
    /// The distributed file of a name (for local copies of native files).
    installed: &'a dyn Fn(&str) -> Option<std::path::PathBuf>,
    mode: SpliceMode,
    /// The packages already looked at by [`Splice::native_requirements`], over the
    /// whole splice (each native requirement is loaded once).
    required: std::cell::RefCell<Vec<String>>,
    /// The native packages whose TeX layer (`Module::preludes`) was spliced.
    preludes: std::cell::RefCell<Vec<&'static str>>,
}

impl Splice<'_> {
    /// The file `name.ext`: in the document directories, else through kpathsea; and
    /// whether it was found locally.
    fn locate(&self, file: &str) -> Option<(std::path::PathBuf, bool)> {
        if let Some(local) = self.dirs.find(&[file]) {
            Some((local, true))
        } else {
            (self.find)(file).map(|p| (p, false))
        }
    }

    /// The definitions of a local copy of the native class or package `name` that
    /// differ from the distributed file, as a region to splice after its
    /// `\documentclass`/`\usepackage` (SPEC §5.8 "Local copies of native classes"):
    /// applied ones as written, the others as `\FolioNotFollowed{name}`. `None` without
    /// a local copy, a distributed file, or a difference.
    fn local_copy(&self, name: &str, class: bool) -> Option<(std::path::PathBuf, String)> {
        if !self.may_execute(true) {
            return None;
        }
        let file = format!("{name}.{}", if class { "cls" } else { "sty" });
        let local = self.dirs.find(std::slice::from_ref(&file))?;
        let same = |p: &std::path::Path| {
            std::fs::canonicalize(p).ok() == std::fs::canonicalize(&local).ok()
        };
        let dist = (self.installed)(&file).filter(|p| !same(p))?;
        let read = |p: &std::path::Path| {
            let b = std::fs::read(p).ok()?;
            (b.len() <= 1 << 20).then(|| String::from_utf8_lossy(&b).into_owned())
        };
        let (l, d) = (read(&local)?, read(&dist)?);
        let outcomes = super::localcopy::differing_definitions(package_text(&l), package_text(&d));
        if outcomes.is_empty() {
            return None;
        }
        let mut t = format!("\\FolioPackage{{{file}}}{{}}%\n");
        if outcomes.len() > super::localcopy::MAX_CHANGES {
            // another version of the file, not a modified copy: folio follows the
            // distributed one (one warning)
            t.push_str(&format!(
                "\\FolioNotFollowed{{{file}: {} differing definitions}}\n\\FolioEndPackage{{{file}}}",
                outcomes.len()
            ));
            return Some((local, t));
        }
        for o in outcomes {
            match o {
                super::localcopy::Outcome::Apply(def) => t.push_str(&def),
                super::localcopy::Outcome::Warn(n) => {
                    t.push_str(&format!("\\FolioNotFollowed{{{n}}}"));
                }
            }
            t.push('\n');
        }
        t.push_str(&format!("\\FolioEndPackage{{{file}}}"));
        Some((local, t))
    }

    /// May the loader execute a file found locally (`true`) or through kpathsea?
    fn may_execute(&self, local: bool) -> bool {
        match self.mode {
            SpliceMode::All => true,
            SpliceMode::LocalOnly => local,
            SpliceMode::None => false,
        }
    }

    /// The native packages a file that is not executed requires (§5.8): the native
    /// names of its unconditional `\RequirePackage`/`\usepackage`s (outside any
    /// group, so not in option code), through the files it requires that have no
    /// module, with their options. Each package is looked at once per splice.
    fn native_requirements(&self, body: &str, depth: u32, out: &mut Vec<(String, String)>) {
        if depth > 10 {
            return;
        }
        for (opts, names) in top_level_requires(body) {
            for name in names {
                let stem = name.rsplit('/').next().unwrap_or(&name).to_string();
                {
                    let mut seen = self.required.borrow_mut();
                    if seen.contains(&stem) {
                        continue;
                    }
                    seen.push(stem.clone());
                }
                if is_native(&stem) {
                    out.push((opts.clone(), name));
                } else if let Some((path, _)) = self.locate(&format!("{name}.sty")) {
                    if let Ok(bytes) = std::fs::read(&path) {
                        let t = String::from_utf8_lossy(&bytes);
                        self.native_requirements(package_text(&t), depth + 1, out);
                    }
                }
            }
        }
    }
}

/// The `\RequirePackage`/`\usepackage` uses of a package text at brace depth 0
/// (outside comments): (options, names).
fn top_level_requires(t: &str) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    let b = t.as_bytes();
    let (mut i, mut depth) = (0usize, 0i32);
    while i < b.len() {
        match b[i] {
            b'%' => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'{' => depth += 1,
            b'}' => depth -= 1,
            b'\\' if depth == 0 => {
                let rest = &t[i..];
                let kw = [
                    "\\RequirePackageWithOptions",
                    "\\RequirePackage",
                    "\\usepackage",
                ]
                .into_iter()
                .find(|kw| rest.starts_with(kw));
                if let Some(u) = kw.and_then(|kw| parse_use(t, i, kw, false)) {
                    i = u.end;
                    out.push((u.opts, u.names));
                    continue;
                }
                i += 1;
            }
            b'\\' => i += 1,
            _ => {}
        }
        i += 1;
    }
    out
}

struct Use {
    /// Byte range of the whole command in the text.
    end: usize,
    opts: String,
    names: Vec<String>,
    class: bool,
}

/// Parses `\usepackage[o]{a,b}[date]` starting at the backslash.
fn parse_use(text: &str, at: usize, kw: &str, class: bool) -> Option<Use> {
    let b = text.as_bytes();
    let mut i = at + kw.len();
    if b.get(i)
        .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'@')
    {
        return None;
    }
    let skip_ws = |i: &mut usize| {
        while *i < b.len() && (b[*i] == b' ' || b[*i] == b'\t' || b[*i] == b'\n' || b[*i] == b'\r')
        {
            *i += 1;
        }
    };
    skip_ws(&mut i);
    let mut opts = String::new();
    if b.get(i) == Some(&b'[') {
        let e = text[i..].find(']')? + i;
        opts = text[i + 1..e].to_string();
        i = e + 1;
        skip_ws(&mut i);
    }
    if b.get(i) != Some(&b'{') {
        return None;
    }
    let e = text[i..].find('}')? + i;
    let names = text[i + 1..e]
        .split(',')
        .map(|n| {
            n.lines()
                .map(|l| l.split('%').next().unwrap_or(""))
                .collect::<String>()
                .trim()
                .to_string()
        })
        .filter(|n| !n.is_empty())
        .collect();
    i = e + 1;
    let mut j = i;
    skip_ws(&mut j);
    if b.get(j) == Some(&b'[') {
        if let Some(e) = text[j..].find(']') {
            i = j + e + 1;
        }
    }
    let opts = opts
        .lines()
        .map(|l| l.split('%').next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join(" ");
    Some(Use {
        end: i,
        opts,
        names,
        class,
    })
}

/// The text of a package file up to a `\endinput` at the start of a line.
fn package_text(t: &str) -> &str {
    let mut off = 0;
    for line in t.split_inclusive('\n') {
        if line.trim_start().starts_with("\\endinput") {
            return &t[..off];
        }
        off += line.len();
    }
    t
}

fn splice_rec(
    cx: &Splice<'_>,
    text: &str,
    done: &mut Vec<SplicedPackage>,
    depth: u32,
    in_class: bool,
    budget: &mut usize,
) -> (String, folio_diag::SpliceMap) {
    if depth > 10
        || !(text.contains("package")
            || text.contains("Package")
            || text.contains("class")
            || text.contains("theme"))
    {
        return (
            text.to_string(),
            folio_diag::SpliceMap::identity(text.len()),
        );
    }
    let mut out = String::with_capacity(text.len());
    let mut map = folio_diag::SpliceMap::default();
    // the copy run in progress: input offset, output offset
    let mut run = (0usize, 0usize);
    let mut i = 0;
    let mut in_comment = false;
    let b = text.as_bytes();
    while i < b.len() {
        let c = b[i];
        if in_comment {
            let ch = text[i..].chars().next().unwrap_or('?');
            out.push(ch);
            in_comment = ch != '\n';
            i += ch.len_utf8();
            continue;
        }
        if c == b'%' {
            in_comment = true;
            out.push('%');
            i += 1;
            continue;
        }
        if c != b'\\' {
            let ch = text[i..].chars().next().unwrap_or('?');
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        let rest = &text[i..];
        if rest.starts_with("\\begin{document}") {
            out.push_str(rest);
            break;
        }
        // beamer themes (SPEC §5.10.5): a local theme file, else the one folio ships
        if let Some(kw) = crate::packages::beamer::themes::SPLICED
            .iter()
            .find(|kw| rest.starts_with(**kw))
        {
            if let Some(u) = parse_use(text, i, kw, false) {
                map.copy(run.1, out.len() - run.1, run.0);
                let cmd = &kw[1..];
                let mut any = false;
                for name in &u.names {
                    let Some((path, body, local)) = beamer_theme(cmd, name, cx.dirs) else {
                        continue;
                    };
                    // theme files are read in every mode (SPEC §5.10.5): folio's own are
                    // data, and a local theme is the document's look; the expansion limits
                    // a document hits are seldom theirs
                    let _ = local;
                    let stem = crate::packages::beamer::themes::file_name(cmd, name)
                        .unwrap_or_default()
                        .trim_end_matches(".sty")
                        .to_string();
                    if body.len() > *budget || unsafe_package_text(&body) {
                        continue;
                    }
                    *budget -= body.len();
                    done.push(SplicedPackage {
                        name: stem.clone(),
                        path: path.clone(),
                        local,
                    });
                    let body = package_text(&body).to_string();
                    let (inner, imap) = splice_rec(cx, &body, done, depth + 1, false, budget);
                    // the theme's options, for the themes folio builds natively
                    let head = format!(
                        "\\FolioPackage{{{stem}}}{{{o}}}%\n\\folio@themeoptions{{{stem}}}{{{o}}}%\n",
                        o = u.opts.trim()
                    );
                    let file = map.add_file(path_name(&path), &body);
                    map.synthetic(out.len(), head.len(), i);
                    out.push_str(&head);
                    map.nested(out.len(), file, imap);
                    out.push_str(&inner);
                    let tail = format!("\n\\FolioEndPackage{{{stem}}}");
                    map.synthetic(out.len(), tail.len(), i);
                    out.push_str(&tail);
                    any = true;
                }
                if !any {
                    map.copy(out.len(), u.end - i, i);
                    out.push_str(&text[i..u.end]);
                }
                i = u.end;
                run = (i, out.len());
                continue;
            }
        }
        let found = [
            ("\\usepackage", false),
            ("\\RequirePackage", false),
            ("\\RequirePackageWithOptions", false),
            ("\\documentclass", true),
            ("\\LoadClass", true),
        ]
        .iter()
        .filter(|(kw, _)| rest.starts_with(kw))
        .find_map(|(kw, class)| parse_use(text, i, kw, *class).map(|u| (*kw, u)));
        let Some((kw, u)) = found else {
            out.push('\\');
            if let Some(n) = text[i + 1..].chars().next() {
                out.push(n);
                i += 1 + n.len_utf8();
            } else {
                i += 1;
            }
            continue;
        };
        map.copy(run.1, out.len() - run.1, run.0);
        let kw = if in_class && kw == "\\LoadClass" {
            "\\documentclass"
        } else {
            kw
        };
        let mut native = Vec::new();
        // native packages required by files that are not executed (§5.8)
        let mut required: Vec<(String, String)> = Vec::new();
        let mut pieces = Vec::new();
        // the differing definitions of local copies of native files
        let mut copies: Vec<String> = Vec::new();
        for name in &u.names {
            let stem = name.rsplit('/').next().unwrap_or(name).to_string();
            if is_native(&stem) {
                native.push(name.clone());
                if !done.iter().any(|d| d.name == format!("{stem}#local")) {
                    if let Some((path, t)) = cx.local_copy(name, u.class) {
                        done.push(SplicedPackage {
                            name: format!("{stem}#local"),
                            path,
                            local: true,
                        });
                        copies.push(t);
                    }
                }
                continue;
            }
            if done.iter().any(|d| d.name == stem) {
                continue;
            }
            let ext = if u.class { "cls" } else { "sty" };
            let Some((path, is_local)) = cx.locate(&format!("{name}.{ext}")) else {
                native.push(name.clone());
                continue;
            };
            let Ok(bytes) = std::fs::read(&path) else {
                native.push(name.clone());
                continue;
            };
            let text_of = String::from_utf8_lossy(&bytes).into_owned();
            let body = package_text(&text_of);
            if let Some(n) = native_copy(body) {
                // a renamed copy of a native package (diffyqs' `mywrapfig`): that
                // package (SPEC §5.8, D-086)
                if !native.iter().any(|x| x == n) {
                    native.push(n.to_string());
                }
                continue;
            }
            if !cx.may_execute(is_local)
                || bytes.len() > (1 << 20)
                || bytes.len() > *budget
                || unsafe_package_text(body)
            {
                // not executed: ignored, as without a file, but what it requires
                // natively is loaded
                native.push(name.clone());
                cx.required.borrow_mut().push(stem.clone());
                cx.native_requirements(body, 0, &mut required);
                continue;
            }
            *budget -= bytes.len();
            done.push(SplicedPackage {
                name: stem.clone(),
                path,
                local: is_local,
            });
            let (inner, imap) = splice_rec(cx, body, done, depth + 1, u.class, budget);
            let head = format!("\\FolioPackage{{{stem}}}{{{}}}%\n", u.opts.trim());
            let file = map.add_file(path_name(&done[done.len() - 1].path), body);
            pieces.push((
                head,
                inner,
                imap,
                file,
                format!("\n\\FolioEndPackage{{{stem}}}"),
            ));
        }
        if u.class {
            // packages a native class loads for an option (revtex's `amsmath`)
            let opts: Vec<&str> = u.opts.split(',').map(str::trim).collect();
            for n in &native {
                let Some(spec) = folio_syntax::manifest::lookup(n) else {
                    continue;
                };
                for (o, p) in spec.option_requires {
                    if opts.contains(o) && !cx.required.borrow().iter().any(|r| r == p) {
                        cx.required.borrow_mut().push((*p).to_string());
                        required.push((String::new(), (*p).to_string()));
                    }
                }
            }
        }
        if u.class && !native.is_empty() {
            map.copy(out.len(), u.end - i, i);
            out.push_str(&text[i..u.end]);
            if native.iter().any(|n| n == "beamer") && depth == 0 {
                // beamer's default theme comes with the class (SPEC §5.10.5)
                let base = crate::packages::beamer::themes::BASE;
                let (inner, _) = splice_rec(cx, base, done, depth + 1, false, budget);
                map.synthetic(out.len(), inner.len(), i);
                out.push_str(&inner);
            }
        } else if !native.is_empty() {
            let opts = if u.opts.trim().is_empty() {
                String::new()
            } else {
                format!("[{}]", u.opts)
            };
            let t = format!("{kw}{opts}{{{}}}", native.join(","));
            map.synthetic(out.len(), t.len(), i);
            out.push_str(&t);
        }
        for (opts, name) in required {
            let opts = if opts.trim().is_empty() {
                String::new()
            } else {
                format!("[{opts}]")
            };
            let kw = if u.class { "\\usepackage" } else { kw };
            let t = format!("{kw}{opts}{{{name}}}");
            map.synthetic(out.len(), t.len(), i);
            out.push_str(&t);
        }
        // the TeX macro layer of native packages (`Module::preludes`), theirs and their
        // requirements', once each
        let mut wanted: Vec<&str> = Vec::new();
        let mut queue: Vec<&str> = native.iter().map(String::as_str).collect();
        while let Some(n) = queue.pop() {
            if wanted.contains(&n) {
                continue;
            }
            wanted.push(n);
            if let Some(spec) = folio_syntax::manifest::lookup(n) {
                queue.extend(spec.requires.iter().copied());
            }
        }
        for n in wanted.into_iter().rev() {
            let Some(text) = crate::packages::prelude(n) else {
                continue;
            };
            let Some(spec) = folio_syntax::manifest::lookup(n) else {
                continue;
            };
            if cx.preludes.borrow().contains(&spec.name) {
                continue;
            }
            cx.preludes.borrow_mut().push(spec.name);
            let (inner, _) = splice_rec(cx, text, done, depth + 1, false, budget);
            let t = format!(
                "\\FolioPackage{{{n}}}{{{}}}%\n{inner}\n\\FolioEndPackage{{{n}}}",
                u.opts.trim()
            );
            map.synthetic(out.len(), t.len(), i);
            out.push_str(&t);
        }
        for (head, inner, imap, file, tail) in pieces {
            map.synthetic(out.len(), head.len(), i);
            out.push_str(&head);
            map.nested(out.len(), file, imap);
            out.push_str(&inner);
            map.synthetic(out.len(), tail.len(), i);
            out.push_str(&tail);
        }
        for t in copies {
            map.synthetic(out.len(), t.len(), i);
            out.push_str(&t);
        }
        i = u.end;
        run = (i, out.len());
    }
    map.copy(run.1, out.len() - run.1, run.0);
    (out, map)
}

/// The theme file of `\\<cmd>{name}` (SPEC §5.10.5): a local `beamer..theme<name>.sty`,
/// else the one folio ships; (path, text, local).
fn beamer_theme(
    cmd: &str,
    name: &str,
    dirs: &crate::SearchDirs,
) -> Option<(std::path::PathBuf, String, bool)> {
    let file = crate::packages::beamer::themes::file_name(cmd, name)?;
    if let Some(p) = dirs.find(&[&file]) {
        let bytes = std::fs::read(&p).ok()?;
        if bytes.len() > (1 << 20) {
            return None;
        }
        return Some((p, String::from_utf8_lossy(&bytes).into_owned(), true));
    }
    let t = crate::packages::beamer::themes::shipped(cmd, name)?;
    Some((
        std::path::PathBuf::from(format!("folio:{file}")),
        t.to_string(),
        false,
    ))
}

/// The name a package file is shown under in diagnostics.
fn path_name(p: &std::path::Path) -> String {
    p.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s5_8_splice_local_packages() {
        let dir = std::env::temp_dir().join(format!("folio-splice-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        std::fs::write(
            dir.join("mine.sty"),
            "\\RequirePackage{inner}\\def\\a@b{x}\n\\endinput\nafter",
        )
        .expect("write");
        std::fs::write(dir.join("inner.sty"), "\\newcommand\\inner{i}").expect("write");
        std::fs::write(dir.join("bad.sty"), "\\def\\x{").expect("write");
        let none = |_: &str| None;
        let (t, done) = splice_packages(
            "\\documentclass{article}\\usepackage[opt]{amsmath,mine,bad}\\usepackage{mine}\\begin{document}\\usepackage{x}",
            &crate::SearchDirs::single(&dir),
            &none,
            SpliceMode::All,
        );
        assert!(t.contains("\\usepackage[opt]{amsmath,bad}"), "{t}");
        assert!(
            t.contains("\\FolioPackage{mine}{opt}%\n\\FolioPackage{inner}{}%\n\\newcommand"),
            "{t}"
        );
        assert!(!t.contains("after"));
        assert_eq!(
            done.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(),
            ["mine", "inner"]
        );
        assert!(t.ends_with("\\begin{document}\\usepackage{x}"));
        let (t2, _) = splice_packages(
            "\\usepackage{mine}",
            &crate::SearchDirs::single(&dir),
            &none,
            SpliceMode::None,
        );
        assert_eq!(t2, "\\usepackage{mine}");
    }

    #[test]
    fn s5_8_renamed_copy_of_a_native_package_is_that_package() {
        let dir = std::env::temp_dir().join(format!("folio-splice-copy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        std::fs::write(
            dir.join("mywrapfig.sty"),
            "\\newdimen\\WF@size\n\\def\\wrapfigure{\\wrapfloat{figure}}\n",
        )
        .expect("write");
        let none = |_: &str| None;
        let (t, done) = splice_packages(
            "\\usepackage{mywrapfig}\\begin{document}",
            &crate::SearchDirs::single(&dir),
            &none,
            SpliceMode::All,
        );
        assert_eq!(t, "\\usepackage{wrapfig}\\begin{document}");
        assert!(done.is_empty());
    }

    #[test]
    fn s5_8_unexecuted_files_load_their_native_requirements() {
        let dir = std::env::temp_dir().join(format!("folio-splice-req-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        // unbalanced braces: never executed; its unconditional requirements still load,
        // through a package without a module, but not those inside option code
        std::fs::write(
            dir.join("big.sty"),
            "\\RequirePackage[hyphens]{url}\\RequirePackage{helper}\n\
             \\DeclareOption{g}{\\RequirePackage{geometry}}\n\\def\\x{",
        )
        .expect("write");
        std::fs::write(dir.join("helper.sty"), "\\RequirePackage{booktabs,url}").expect("write");
        std::fs::write(
            dir.join("big.cls"),
            "\\LoadClass{article}\\RequirePackage{hyperref}{",
        )
        .expect("write");
        let none = |_: &str| None;
        let dirs = crate::SearchDirs::single(&dir);
        let (t, done) = splice_packages(
            "\\documentclass{big}\\usepackage{big}\\begin{document}",
            &dirs,
            &none,
            SpliceMode::All,
        );
        assert!(done.iter().all(|d| d.name != "big"), "{done:?}");
        assert_eq!(
            t,
            "\\documentclass{big}\\usepackage{hyperref}\\usepackage{big}\
             \\usepackage[hyphens]{url}\\usepackage{booktabs}\\begin{document}"
        );
        // a native class's option packages (revtex's `amsmath`)
        let (t, _) = splice_packages(
            "\\documentclass[aps,amsmath]{revtex4-2}\\begin{document}",
            &dirs,
            &none,
            SpliceMode::All,
        );
        assert_eq!(
            t,
            "\\documentclass[aps,amsmath]{revtex4-2}\\usepackage{amsmath}\\begin{document}"
        );
        // SpliceMode::None executes nothing but still loads the requirements
        std::fs::write(dir.join("ok.sty"), "\\RequirePackage{xcolor}").expect("write");
        let (t, done) = splice_packages("\\usepackage{ok}", &dirs, &none, SpliceMode::None);
        assert!(done.is_empty());
        assert_eq!(t, "\\usepackage{ok}\\usepackage{xcolor}");
    }
}
