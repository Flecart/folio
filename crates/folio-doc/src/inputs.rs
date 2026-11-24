//! Splicing of the document's own files (SPEC §5.8 "Document files"): `\input`,
//! `\include`, the `import` package's `\import`/`\subimport` (and `\inputfrom`,
//! `\includefrom`, `\subinputfrom`, `\subincludefrom`), subfiles' `\subfile`, and
//! listings' `\lstinputlisting`.
//!
//! This is a source-level operation done before parsing, so that macro definitions and
//! scopes run across files as in LaTeX. File names are expanded first, as TeX expands
//! the name it reads: the splicer keeps the parameterless macros defined so far in
//! source order (`\newcommand`, `\renewcommand`, `\providecommand`,
//! `\DeclareRobustCommand`, `\def`, `\gdef`, `\edef`, `\xdef`; definitions in spliced
//! files count) and `\jobname`, so `\input{\olpath/sty/x}` after
//! `\newcommand{\olpath}{.}` reads `./sty/x.tex`. A name that still holds a command
//! after expansion (a macro with parameters, a conditional) is reported as not found.
//! A macro with arguments whose whole body is one splicing command (a user
//! `\subimport` wrapper, `note_wrapper`) is spliced at its uses with the arguments
//! substituted; other commands that splice files from inside a macro body are not
//! seen: the splice runs before the expander (D-038).
//!
//! Files the document writes itself (D-111): after `\openout\s=f`, a command whose
//! definition writes to `\s` (`\answer`) starts a region up to `\end<command>` that is
//! left out where it stands and spliced, region by region as `\item[]`..`\bigskip`,
//! where `\input f` finds no file (`note_openout`, `note_writer`, `written_region`).

use crate::SearchDirs;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Splicing more deeply nested than this stops (a file including itself).
const MAX_DEPTH: u32 = 16;
/// Macro expansions in one file name.
const MAX_NAME_EXPANSIONS: usize = 64;

/// Splices the document's files into `text` (see the module docs), looking names up
/// in `dirs` (each directory in turn, the name as given and with `.tex`).
/// Commented-out uses are ignored. Returns the text and the names that were not found
/// (those uses are dropped).
pub fn inline_inputs(text: &str, dirs: &SearchDirs) -> (String, Vec<String>) {
    inline_inputs_job(text, dirs, "")
}

/// [`inline_inputs`] for a main file whose `\jobname` is `jobname`.
pub fn inline_inputs_job(text: &str, dirs: &SearchDirs, jobname: &str) -> (String, Vec<String>) {
    let (out, missing, _) = inline_inputs_mapped(text, dirs, jobname);
    (out, missing)
}

/// [`inline_inputs_job`] with the segment table of the result (SPEC §9.4): runs copied
/// from `text` map to it, the text of each spliced file to that file (named by the path
/// it was read from, its search directory joined with the name), and the text the
/// splice writes itself (`\clearpage`, `\graphicspath`, `lstlisting`, the bodies of
/// splice wrappers and written regions) to the command that wrote it.
pub fn inline_inputs_mapped(
    text: &str,
    dirs: &SearchDirs,
    jobname: &str,
) -> (String, Vec<String>, folio_diag::SpliceMap) {
    let mut s = Splicer {
        dirs,
        defs: HashMap::new(),
        wrappers: HashMap::new(),
        graphics_dirs: std::collections::HashSet::new(),
        jobname: jobname.to_string(),
        missing: Vec::new(),
        streams: HashMap::new(),
        writers: HashMap::new(),
        written: HashMap::new(),
    };
    let (out, map) = s.rec(text, Path::new(""), 0);
    (out, s.missing, map)
}

/// `text` has commands that splice files.
pub fn has_inputs(text: &str) -> bool {
    text.contains("\\input")
        || text.contains("\\include")
        || text.contains("\\lstinputlisting")
        || text.contains("\\import")
        || text.contains("\\subimport")
        || text.contains("\\subfile")
}

struct Splicer<'a> {
    dirs: &'a SearchDirs,
    /// Parameterless macros defined so far (name without `\`, body).
    defs: HashMap<String, String>,
    /// Macros with arguments whose whole body is one splicing command
    /// (`\newcommand{\inputpdft}[2]{\subimport*{figures/}{#1.pdf_t}}`): name to
    /// (argument count, body).
    wrappers: HashMap<String, (usize, String)>,
    /// The directories of imported files added to the `\graphicspath`.
    graphics_dirs: std::collections::HashSet<String>,
    jobname: String,
    missing: Vec<String>,
    /// `\openout\stream=file` seen so far: stream name (without `\`) to file name.
    streams: HashMap<String, String>,
    /// Commands whose definition writes to an open stream (`\answer`), and the file
    /// (D-111).
    writers: HashMap<String, String>,
    /// The regions collected for each written file, in document order.
    written: HashMap<String, Vec<String>>,
}

/// How a splicing command reads its file.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// `\input`: the file, then a line end.
    Input,
    /// `\include`: `\clearpage` before and after.
    Include,
    /// `\subfile`: the body between `\begin{document}` and `\end{document}`; nested
    /// names are relative to the file's directory.
    Subfile,
}

/// The splicing commands with a directory argument (import package): name, whether the
/// directory is relative to the current one (`sub`), and how the file is read.
const IMPORTS: &[(&str, bool, Kind)] = &[
    ("subincludefrom", true, Kind::Include),
    ("subinputfrom", true, Kind::Input),
    ("subimport", true, Kind::Input),
    ("includefrom", false, Kind::Include),
    ("inputfrom", false, Kind::Input),
    ("import", false, Kind::Input),
];

/// The control word at the start of `s` (after its `\`), letters and `@`.
fn control_word(s: &str) -> &str {
    let e = s
        .find(|c: char| !(c.is_ascii_alphabetic() || c == '@'))
        .unwrap_or(s.len());
    &s[..e]
}

/// A balanced `{...}` group at the start of `s` (after blanks): its contents and the
/// bytes used.
fn group(s: &str) -> Option<(&str, usize)> {
    let t = s.trim_start_matches([' ', '\t', '\n', '\r']);
    let skipped = s.len() - t.len();
    let r = t.strip_prefix('{')?;
    let mut depth = 1usize;
    let mut esc = false;
    for (i, c) in r.char_indices() {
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
                    return Some((&r[..i], skipped + i + 2));
                }
            }
            _ => {}
        }
    }
    None
}

/// The first `pat` in `text` that is not in a comment.
fn find_uncommented(text: &str, pat: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(i) = text[from..].find(pat).map(|i| i + from) {
        let line = &text[text[..i].rfind('\n').map_or(0, |n| n + 1)..i];
        let commented = line
            .char_indices()
            .any(|(j, c)| c == '%' && (j == 0 || !line[..j].ends_with('\\')));
        if !commented {
            return Some(i);
        }
        from = i + pat.len();
    }
    None
}

impl Splicer<'_> {
    /// Expands the macros in a file name (TeX expands what `\input` reads); braces and
    /// surrounding blanks are dropped.
    fn expand_name(&self, raw: &str) -> String {
        let mut s = raw.to_string();
        for _ in 0..MAX_NAME_EXPANSIONS {
            let Some(i) = s.find('\\') else { break };
            let w = control_word(&s[i + 1..]);
            let body = if w == "jobname" {
                self.jobname.clone()
            } else if let Some(b) = self.defs.get(w) {
                b.clone()
            } else {
                break;
            };
            let mut end = i + 1 + w.len();
            // a control word eats the blanks after it
            while s[end..].starts_with(' ') {
                end += 1;
            }
            s.replace_range(i..end, &body);
        }
        s.replace(['{', '}'], "").trim().to_string()
    }

    /// Records a parameterless macro definition at `rest` (which starts with `\cmd`,
    /// `cmd` being one of the definers). Nothing is consumed: the text is copied.
    fn note_definition(&mut self, cmd: &str, rest: &str) {
        let mut r = &rest[1 + cmd.len()..];
        let newcmd = !cmd.ends_with("def");
        if newcmd {
            r = r.trim_start();
            r = r.strip_prefix('*').unwrap_or(r);
        }
        let r0 = r.trim_start();
        // the name: `{\x}` or `\x`
        let (name, after) = if let Some(inner) = r0.strip_prefix('{').filter(|_| newcmd) {
            let Some(e) = inner.find('}') else { return };
            let n = inner[..e].trim();
            (n.strip_prefix('\\').unwrap_or(""), &inner[e + 1..])
        } else if let Some(x) = r0.strip_prefix('\\') {
            let w = control_word(x);
            (w, &x[w.len()..])
        } else {
            return;
        };
        if name.is_empty() || control_word(name) != name {
            return;
        }
        let mut after = after;
        if newcmd {
            let t = after.trim_start();
            if let Some(o) = t.strip_prefix('[') {
                // `[n]` arguments: only `[0]` is parameterless; a macro with arguments
                // whose body is one splicing command is a wrapper
                let Some(e) = o.find(']') else { return };
                let n: usize = o[..e].trim().parse().unwrap_or(0);
                if n > 0 {
                    let a = o[e + 1..].trim_start();
                    if !a.starts_with('[') {
                        if let Some((body, _)) = group(a) {
                            self.note_wrapper(name, n, body);
                        }
                    }
                    return;
                }
                after = &o[e + 1..];
            }
        } else if !after.starts_with('{') {
            // `\def\x#1{..}` (a parameter text)
            return;
        }
        let Some((body, _)) = group(after) else {
            return;
        };
        if cmd == "providecommand" && self.defs.contains_key(name) {
            return;
        }
        let body = if matches!(cmd, "edef" | "xdef") {
            self.expand_name(body)
        } else {
            body.to_string()
        };
        self.defs.insert(name.to_string(), body);
    }

    /// A macro `name` with `n` arguments: a wrapper when its body (comments and blanks
    /// aside) is one splicing command (SPEC §5.8 "Document files").
    fn note_wrapper(&mut self, name: &str, n: usize, body: &str) {
        let b: String = body
            .lines()
            .map(|l| l.split('%').next().unwrap_or(""))
            .collect::<Vec<_>>()
            .join(" ");
        let b = b.trim();
        let Some(x) = b.strip_prefix('\\') else {
            self.wrappers.remove(name);
            return;
        };
        let w = control_word(x);
        let splice =
            matches!(w, "input" | "include" | "subfile") || IMPORTS.iter().any(|(n, _, _)| *n == w);
        // the command and its braced arguments make up the whole body
        let mut r = x[w.len()..].strip_prefix('*').unwrap_or(&x[w.len()..]);
        let mut groups = 0;
        while let Some((_, used)) = group(r.trim_start()) {
            r = &r.trim_start()[used..];
            groups += 1;
        }
        if splice && groups > 0 && r.trim().is_empty() {
            self.wrappers.insert(name.to_string(), (n, b.to_string()));
        } else {
            self.wrappers.remove(name);
        }
    }

    /// `\usepackage[..]{a,b}` of the document's own `.sty` files: their splice wrappers
    /// (`note_wrapper`) are known to the document (the files themselves are read as
    /// packages, not spliced).
    fn note_package_wrappers(&mut self, after: &str, rel: &Path) {
        let mut t = after.trim_start();
        if let Some(o) = t.strip_prefix('[') {
            let Some(e) = o.find(']') else { return };
            t = o[e + 1..].trim_start();
        }
        let Some((names, _)) = group(t) else { return };
        for n in names.split(',') {
            let n = n.trim();
            if n.is_empty() {
                continue;
            }
            let Some((text, _, _)) = self.read(&format!("{n}.sty"), rel) else {
                continue;
            };
            let mut from = 0;
            while let Some(k) = text[from..].find("\\newcommand") {
                let at = from + k;
                self.note_definition("newcommand", &text[at..]);
                from = at + 1;
            }
        }
    }

    /// A use of a wrapper (`\inputpdft{name}{..}`): its arguments substituted into the
    /// body, which is spliced. Returns the bytes used.
    fn wrapper_use(
        &mut self,
        w: &str,
        rest: &str,
        rel: &Path,
        depth: u32,
        out: &mut String,
    ) -> Option<usize> {
        let (n, body) = self.wrappers.get(w)?.clone();
        let mut r = &rest[1 + w.len()..];
        let mut used = 1 + w.len();
        let mut args = Vec::new();
        for _ in 0..n {
            let t = r.trim_start();
            let (g, u) = group(t)?;
            args.push(g.to_string());
            used += (r.len() - t.len()) + u;
            r = &t[u..];
        }
        let mut text = body;
        for (k, a) in args.iter().enumerate().rev() {
            text = text.replace(&format!("#{}", k + 1), a);
        }
        out.push_str(&self.rec(&text, rel, depth + 1).0);
        Some(used)
    }

    /// `\openout\stream=file` (after `\openout`): records the stream's file.
    fn note_openout(&mut self, after: &str) {
        let Some(r) = after.trim_start().strip_prefix('\\') else {
            return;
        };
        let stream = control_word(r);
        let r = r[stream.len()..].trim_start();
        let r = r.strip_prefix('=').unwrap_or(r).trim_start();
        let e = r
            .find(|c: char| c.is_whitespace() || c == '\\' || c == '%')
            .unwrap_or(r.len());
        let file = r[..e].trim_end_matches(".tex");
        if !stream.is_empty() && !file.is_empty() {
            self.streams.insert(stream.to_string(), file.to_string());
        }
    }

    /// `\def\cmd{..\write\stream..}` (or `\long\def`, `\newcommand`) with an open
    /// `stream`: `\cmd` starts a region that the document writes to the stream's file,
    /// up to `\endcmd` (D-111).
    fn note_writer(&mut self, cmd: &str, rest: &str) {
        let r = rest[1 + cmd.len()..].trim_start();
        let r = r.strip_prefix('{').unwrap_or(r);
        let Some(x) = r.strip_prefix('\\') else {
            return;
        };
        let name = control_word(x);
        if name.is_empty() {
            return;
        }
        let after = &x[name.len()..];
        let Some(b) = after.find('{') else { return };
        let Some((body, _)) = group(&after[b..]) else {
            return;
        };
        for (stream, file) in &self.streams {
            if body.contains(&format!("\\write\\{stream}"))
                && !body.contains(&format!("\\end{name}"))
            {
                self.writers.insert(name.to_string(), file.clone());
                return;
            }
        }
    }

    /// A use of a writer command (`\answer ... \endanswer`, D-111): the region is
    /// collected for its file and left out here. Returns the bytes used.
    fn written_region(&mut self, w: &str, rest: &str) -> Option<usize> {
        let file = self.writers.get(w)?.clone();
        let body = &rest[1 + w.len()..];
        // a letter after the name is another command (`\answers`)
        let end_cmd = format!("\\end{w}");
        let mut from = 0;
        let e = loop {
            let j = body[from..].find(&end_cmd)? + from;
            let next = body[j + end_cmd.len()..].chars().next();
            if !next.is_some_and(|c| c.is_ascii_alphabetic() || c == '@') {
                break j;
            }
            from = j + end_cmd.len();
        };
        self.written
            .entry(file)
            .or_default()
            .push(body[..e].to_string());
        Some(1 + w.len() + e + end_cmd.len())
    }

    /// Reads `name` relative to the import directory `rel`, then as given (each with
    /// and without `.tex`): the text, the name that matched and the path read.
    fn read(&self, name: &str, rel: &Path) -> Option<(String, PathBuf, PathBuf)> {
        let mut cands: Vec<PathBuf> = Vec::new();
        if !rel.as_os_str().is_empty() {
            cands.push(rel.join(name));
            cands.push(rel.join(format!("{name}.tex")));
        }
        cands.push(PathBuf::from(name));
        cands.push(PathBuf::from(format!("{name}.tex")));
        for d in self.dirs.dirs() {
            for n in &cands {
                let p = d.join(n);
                if p.is_file() {
                    let bytes = std::fs::read(&p).ok()?;
                    return Some((crate::decode_source(&bytes).into_owned(), n.clone(), p));
                }
            }
        }
        None
    }

    /// Splices file `name` read as `kind`; nested names are relative to `rel` (or, for
    /// `\subfile`, to the file's own directory). `map` records the output, `at` is the
    /// splicing command's offset in the text being spliced.
    #[allow(clippy::too_many_arguments)]
    fn splice(
        &mut self,
        out: &mut String,
        map: &mut folio_diag::SpliceMap,
        at: usize,
        name: &str,
        rel: &Path,
        kind: Kind,
        depth: u32,
    ) {
        let Some((text, found, path)) = self.read(name, rel) else {
            // a file the document wrote itself (D-111): the regions written to it
            if let Some(parts) = self.written.remove(name.trim_end_matches(".tex")) {
                let start = out.len();
                for p in parts {
                    let (inner, _) = self.rec(&p, rel, depth + 1);
                    out.push_str("\n\\item[]");
                    out.push_str(&inner);
                    out.push_str("\n\\bigskip\n");
                }
                map.synthetic(start, out.len() - start, at);
                return;
            }
            self.missing.push(name.to_string());
            return;
        };
        // the body: its range in the file's text
        let (body, rel) = match kind {
            Kind::Subfile => {
                let dir = found.parent().map(Path::to_path_buf).unwrap_or_default();
                let body = if find_uncommented(&text, "\\documentclass").is_some() {
                    let b = find_uncommented(&text, "\\begin{document}")
                        .map_or(0, |i| i + "\\begin{document}".len());
                    let e = find_uncommented(&text[b..], "\\end{document}")
                        .map_or(text.len(), |i| b + i);
                    b..e
                } else {
                    0..text.len()
                };
                (body, dir)
            }
            Kind::Input | Kind::Include => (0..text.len(), rel.to_path_buf()),
        };
        let clear = kind == Kind::Include;
        if clear {
            map.synthetic(out.len(), "\\clearpage ".len(), at);
            out.push_str("\\clearpage ");
        }
        let (inner, mut inner_map) = self.rec(&text[body.clone()], &rel, depth + 1);
        if body.start > 0 {
            // offsets in the body are offsets in the file from `body.start` on
            let mut shift = folio_diag::SpliceMap::default();
            shift.copy(0, body.len(), body.start);
            inner_map = inner_map.compose(&shift);
        }
        let start = out.len();
        out.push_str(&inner);
        let f = map.add_file(path.to_string_lossy(), text);
        map.nested(start, f, inner_map);
        let end = out.len();
        out.push(if clear { ' ' } else { '\n' });
        if clear {
            out.push_str("\\clearpage ");
        }
        map.synthetic(end, out.len() - end, at);
    }

    /// Splices the files `text` names; the result and its segment table.
    fn rec(&mut self, text: &str, rel: &Path, depth: u32) -> (String, folio_diag::SpliceMap) {
        if depth > MAX_DEPTH
            || !(has_inputs(text)
                || text.contains("def")
                || text.contains("command")
                || self.writers.keys().any(|w| text.contains(w.as_str()))
                || self.wrappers.keys().any(|w| text.contains(w.as_str())))
        {
            return (
                text.to_string(),
                folio_diag::SpliceMap::identity(text.len()),
            );
        }
        let mut out = String::with_capacity(text.len());
        let mut map = folio_diag::SpliceMap::default();
        // the copy run in progress: output offset, input offset
        let mut run = (0usize, 0usize);
        let b = text.as_bytes();
        let mut i = 0;
        while i < b.len() {
            let c = b[i];
            if c == b'%' {
                // a comment: copy to the line end
                let e = text[i..].find('\n').map_or(text.len(), |n| i + n + 1);
                out.push_str(&text[i..e]);
                i = e;
                continue;
            }
            if c != b'\\' {
                let ch = text[i..].chars().next().unwrap_or('?');
                out.push(ch);
                i += ch.len_utf8();
                continue;
            }
            let rest = &text[i..];
            // what the branches below splice is not a copy of `text`
            map.copy(run.0, out.len() - run.0, run.1);
            run = (out.len(), i);
            if let Some((listing, used)) = self.lst_input(rest) {
                map.synthetic(out.len(), listing.len(), i);
                out.push_str(&listing);
                i += used;
                run = (out.len(), i);
                continue;
            }
            let w = control_word(&rest[1..]);
            if let Some(used) = self.command(w, rest, rel, depth, &mut out, &mut map, i) {
                i += used;
                run = (out.len(), i);
                continue;
            }
            // (not the definition of the wrapper itself)
            let defining = out.ends_with('{') || out.trim_end().ends_with("command");
            let start = out.len();
            if let Some(used) = (!defining && !w.is_empty())
                .then(|| self.wrapper_use(w, rest, rel, depth, &mut out))
                .flatten()
            {
                map.synthetic(start, out.len() - start, i);
                i += used;
                run = (out.len(), i);
                continue;
            }
            if w == "openout" {
                self.note_openout(&rest[1 + w.len()..]);
            }
            if matches!(w, "usepackage" | "RequirePackage") {
                self.note_package_wrappers(&rest[1 + w.len()..], rel);
            }
            // (not the name of the definition itself: `\def\answer`)
            let defined_here = out.trim_end().ends_with("def") || out.ends_with('{');
            if let Some(used) = (!defined_here)
                .then(|| self.written_region(w, rest))
                .flatten()
            {
                i += used;
                run = (out.len(), i);
                continue;
            }
            if matches!(
                w,
                "newcommand"
                    | "renewcommand"
                    | "providecommand"
                    | "DeclareRobustCommand"
                    | "def"
                    | "gdef"
                    | "edef"
                    | "xdef"
            ) {
                self.note_definition(w, rest);
                self.note_writer(w, rest);
            }
            if w.is_empty() {
                // a control symbol stays together (`\%` is not a comment)
                out.push('\\');
                if let Some(n) = rest[1..].chars().next() {
                    out.push(n);
                    i += 1 + n.len_utf8();
                } else {
                    i += 1;
                }
            } else {
                out.push('\\');
                out.push_str(w);
                i += 1 + w.len();
            }
        }
        map.copy(run.0, out.len() - run.0, run.1);
        (out, map)
    }

    /// A splicing command `\w` at `rest` (offset `at` of the text being spliced, whose
    /// output `map` records): splices and returns the bytes used.
    #[allow(clippy::too_many_arguments)]
    fn command(
        &mut self,
        w: &str,
        rest: &str,
        rel: &Path,
        depth: u32,
        out: &mut String,
        map: &mut folio_diag::SpliceMap,
        at: usize,
    ) -> Option<usize> {
        let after = &rest[1 + w.len()..];
        // `\import*` and friends: the star changes nothing here
        let (after, star) = match after.strip_prefix('*') {
            Some(a) => (a, 1),
            None => (after, 0),
        };
        let mut head = 1 + w.len() + star;
        // `\loadglsentries[type]{file}`: the glossary type does not matter here
        let after = match after.strip_prefix('[').filter(|_| w == "loadglsentries") {
            Some(a) => match a.find(']') {
                Some(e) => {
                    head += e + 2;
                    &a[e + 1..]
                }
                None => after,
            },
            None => after,
        };
        match w {
            // glossaries' `\loadglsentries{file}` is an `\input` of entry definitions
            "input" | "include" | "subfile" | "loadglsentries" => {
                let kind = match w {
                    "input" | "loadglsentries" => Kind::Input,
                    "include" => Kind::Include,
                    _ => Kind::Subfile,
                };
                let (raw, used) = if let Some((g, used)) = group(after) {
                    (g.to_string(), used)
                } else if kind == Kind::Input {
                    // `\input file`: up to a blank, a command or a brace
                    let t = after.trim_start_matches([' ', '\t']);
                    let skipped = after.len() - t.len();
                    let e = t
                        .find(|ch: char| ch.is_whitespace() || ch == '\\' || ch == '%' || ch == '}')
                        .unwrap_or(t.len());
                    (t[..e].to_string(), skipped + e)
                } else {
                    return None;
                };
                let name = self.expand_name(&raw);
                // a parameter (`#1`): the splice is in a macro body (a wrapper)
                if name.is_empty() || name.contains('#') {
                    return None;
                }
                // `\input{\jobname.exa}`: a file the document writes itself (D-082) stays
                // a command, which the expander serves when the writer is known
                if raw.contains("\\jobname") && self.read(&name, rel).is_none() {
                    return None;
                }
                self.splice(out, map, at, &name, rel, kind, depth);
                Some(head + used)
            }
            _ => {
                let &(_, sub, kind) = IMPORTS.iter().find(|(n, _, _)| *n == w)?;
                let (dir, u1) = group(after)?;
                let (file, u2) = group(&after[u1..])?;
                if dir.contains('#') || file.contains('#') {
                    return None;
                }
                let dir = self.expand_name(dir);
                let file = self.expand_name(file);
                let base = if sub {
                    rel.join(&dir)
                } else {
                    PathBuf::from(&dir)
                };
                // nested names are relative to the imported file's directory
                let full = base.join(&file);
                let fdir = full.parent().map(Path::to_path_buf).unwrap_or(base);
                let fname = full
                    .file_name()
                    .map(|f| f.to_string_lossy().into_owned())
                    .unwrap_or_default();
                // import's `\Ginput@path`: the imported file's images are found in its
                // directory (here: one more `\graphicspath` entry, once per directory)
                let gdir = fdir.to_string_lossy().into_owned();
                if !gdir.is_empty() && self.graphics_dirs.insert(gdir.clone()) {
                    let g = gdir.trim_end_matches('/');
                    let start = out.len();
                    out.push_str(&format!("\\graphicspath{{{{{g}/}}}}%\n"));
                    map.synthetic(start, out.len() - start, at);
                }
                self.splice(out, map, at, &fname, &fdir, kind, depth);
                Some(head + u1 + u2)
            }
        }
    }

    /// listings' `\lstinputlisting[opts]{file}` at the start of `rest`: the file's lines
    /// as an `lstlisting` environment with the same options (SPEC §5.8), and the bytes
    /// used.
    fn lst_input(&mut self, rest: &str) -> Option<(String, usize)> {
        let after = rest.strip_prefix("\\lstinputlisting")?;
        let mut used = rest.len() - after.len();
        let mut r = after.trim_start();
        used += after.len() - r.len();
        let mut opts = String::new();
        if let Some(o) = r.strip_prefix('[') {
            let e = o.find(']')?;
            opts = o[..e].to_string();
            used += e + 2;
            r = &o[e + 1..];
            let t = r.trim_start();
            used += r.len() - t.len();
            r = t;
        }
        let name_part = r.strip_prefix('{')?;
        let e = name_part.find('}')?;
        let name = self.expand_name(&name_part[..e]);
        used += e + 2;
        let body = self
            .dirs
            .find(std::slice::from_ref(&name))
            .and_then(|p| std::fs::read(p).ok());
        let Some(body) = body else {
            self.missing.push(name);
            return Some((String::new(), used));
        };
        let body = crate::decode_source(&body);
        let body = body.strip_suffix('\n').unwrap_or(&body);
        Some((
            format!("\\begin{{lstlisting}}[{opts}]\n{body}\n\\end{{lstlisting}}"),
            used,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("folio-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("tmp dir");
        d
    }

    /// SPEC §5.8 (listings): `\\lstinputlisting[opts]{file}` becomes an `lstlisting`.
    #[test]
    fn s5_8_lstinputlisting_is_spliced() {
        let dir = tmp("lstin");
        std::fs::write(dir.join("code.py"), "x = 1\n").expect("write");
        let (t, missing) = inline_inputs(
            "a \\lstinputlisting[language=Python]{code.py} b \\lstinputlisting{gone.c}",
            &SearchDirs::single(&dir),
        );
        assert!(
            t.contains("\\begin{lstlisting}[language=Python]\nx = 1\n\\end{lstlisting} b"),
            "{t}"
        );
        assert_eq!(missing, vec!["gone.c".to_string()]);
    }

    #[test]
    fn s5_8_written_answers_are_read_back() {
        // SPEC §5.8, D-111: a command whose definition writes to an `\openout` stream
        // starts a region up to `\end<command>`; the regions are the file's text where
        // the document inputs it
        let d = tmp("answers");
        let src = "\\newwrite\\ans\\immediate\\openout\\ans=answersfile\n\\long\\def\\answer{\\immediate\\write\\ans{x}\\copy}\nQ1 \\answer A one.\n\\endanswer Q2 \\answer A two.\n\\endanswer\nEnd \\input answersfile\n";
        let (out, missing) = inline_inputs(src, &SearchDirs::new(vec![d]));
        assert!(missing.is_empty(), "{missing:?}");
        let end = out.find("End").expect("end");
        assert!(!out[..end].contains("A one."), "{out}");
        assert!(out[end..].contains("\\item[] A one."), "{out}");
        assert!(out[end..].contains("A two."), "{out}");
    }

    #[test]
    fn s5_8_input_is_spliced_and_comments_ignored() {
        let dir = tmp("input");
        std::fs::create_dir_all(dir.join("sub")).expect("tmp dir");
        std::fs::write(dir.join("sub/a.tex"), "AAA \\input{sub/b}").expect("write");
        std::fs::write(dir.join("sub/b.tex"), "BBB").expect("write");
        let (t, missing) = inline_inputs(
            "x \\input{sub/a} % \\input{nope}\n\\input{gone} \\% y",
            &SearchDirs::single(&dir),
        );
        assert!(t.contains("AAA BBB"), "{t}");
        assert!(t.contains("% \\input{nope}"));
        assert_eq!(missing, vec!["gone".to_string()]);
        assert!(t.ends_with("\\% y"));
    }

    /// SPEC §9.4: the segment table of the splice maps the text of each spliced file to
    /// that file (named by the path read, also for a `\\subfile` body) and the copied
    /// text to the main file.
    #[test]
    fn s9_4_input_splice_maps_back_to_the_files() {
        let root = tmp("input-map");
        std::fs::create_dir_all(root.join("paper/sec")).expect("tmp dir");
        std::fs::write(root.join("paper/sec/a.tex"), "AAA\nA2 \\input{sec/b}\n").expect("write");
        std::fs::write(root.join("paper/sec/b.tex"), "BBB").expect("write");
        std::fs::write(
            root.join("paper/part.tex"),
            "\\documentclass[main]{subfiles}\n\\begin{document}\nPART\n\\end{document}\n",
        )
        .expect("write");
        let main = "x\n\\input{sec/a}\n\\subfile{part}\n\\include{sec/b}\ny\n";
        let dirs = SearchDirs::new([root.clone(), root.join("paper")]);
        let (t, missing, map) = inline_inputs_mapped(main, &dirs, "main");
        assert!(missing.is_empty(), "{missing:?}");
        let m = crate::OriginMap::new(Path::new("main.tex"), main, map);
        let names: Vec<PathBuf> = m.files().iter().map(|f| f.path.clone()).collect();
        assert_eq!(
            names,
            [
                PathBuf::from("main.tex"),
                root.join("paper").join("sec/a.tex"),
                root.join("paper").join("sec/b.tex"),
                root.join("paper").join("part.tex"),
            ]
        );
        let at = |w: &str| u32::try_from(t.find(w).expect(w)).expect("small");
        assert_eq!(m.resolve(at("x")), Some((0, 1)));
        assert_eq!(m.resolve(at("A2")), Some((1, 2)));
        assert_eq!(m.resolve(at("BBB")), Some((2, 1)));
        assert_eq!(m.resolve(at("PART")), Some((3, 3)), "{t}");
        assert_eq!(m.resolve(at("y")), Some((0, 5)));
        // the `\\clearpage` of `\\include` stands for the command; the file spliced
        // twice is named once
        assert_eq!(m.resolve(at("\\clearpage")), Some((0, 4)));
        assert_eq!(m.resolve(at("BBB \\clearpage") + 1), Some((2, 1)));
    }

    /// A main file in a subfolder: root-relative names (as on Overleaf) and names next to
    /// the main file both resolve, the root first (SPEC §5.8 "Document files").
    #[test]
    fn s5_8_input_searches_root_then_main_dir() {
        let root = tmp("input-root");
        std::fs::create_dir_all(root.join("paper")).expect("tmp dir");
        std::fs::create_dir_all(root.join("body")).expect("tmp dir");
        std::fs::write(root.join("body/intro.tex"), "INTRO \\input{body/more}").expect("write");
        std::fs::write(root.join("body/more.tex"), "MORE").expect("write");
        std::fs::write(root.join("paper/checklist.tex"), "CHECK").expect("write");
        std::fs::write(root.join("both.tex"), "ROOT").expect("write");
        std::fs::write(root.join("paper/both.tex"), "SUB").expect("write");
        let dirs = SearchDirs::new([root.clone(), root.join("paper")]);
        let (t, missing) = inline_inputs(
            "\\input{body/intro} \\input{checklist} \\input{both}",
            &dirs,
        );
        assert!(missing.is_empty(), "{missing:?}");
        assert!(t.contains("INTRO MORE") && t.contains("CHECK"), "{t}");
        assert!(t.contains("ROOT") && !t.contains("SUB"), "{t}");
    }

    /// SPEC §5.8: file names are expanded with the parameterless macros defined before,
    /// in source order (also in spliced files), and `\\jobname`.
    #[test]
    fn s5_8_input_names_are_expanded() {
        let dir = tmp("input-expand");
        std::fs::create_dir_all(dir.join("sty")).expect("tmp dir");
        std::fs::write(
            dir.join("sty/a.tex"),
            "\\def\\sub{b}A \\input{\\olpath/sty/\\sub}",
        )
        .expect("write");
        std::fs::write(dir.join("sty/b.tex"), "B").expect("write");
        std::fs::write(dir.join("main-x.tex"), "J").expect("write");
        let (t, missing) = inline_inputs_job(
            "\\newcommand{\\olpath}{.}\n\\input{\\olpath/sty/a} \\input{\\jobname-x} \
             \\newcommand\\p[1]{#1}\\input{\\p{q}}",
            &SearchDirs::single(&dir),
            "main",
        );
        assert!(t.contains("A B") && t.contains('J'), "{t}");
        assert_eq!(missing, vec!["\\pq".to_string()]);
    }

    /// SPEC §5.8: `\\import`/`\\subimport` (nested names relative to the imported file)
    /// and `\\subfile` (the body of the document only).
    #[test]
    fn s5_8_splice_wrapper_macro() {
        let d = tmp("wrap");
        std::fs::create_dir_all(d.join("figures")).expect("tmp dir");
        std::fs::write(d.join("figures/a.pdf_t"), "FIGTEXT").expect("write");
        let dirs = SearchDirs::single(&d);
        let (out, missing) = inline_inputs(
            "\\newcommand{\\inputpdft}[2]{\\subimport*{figures/}{#1.pdf_t}}\n\\inputpdft{a}{cap} end",
            &dirs,
        );
        assert!(out.contains("FIGTEXT"), "{out}");
        assert!(!out.contains("{cap}"), "{out}");
        assert!(missing.is_empty(), "{missing:?}");
    }

    #[test]
    fn s5_8_import_and_subfile() {
        let dir = tmp("import");
        std::fs::create_dir_all(dir.join("ch/sec")).expect("tmp dir");
        std::fs::write(
            dir.join("ch/one.tex"),
            "ONE \\subimport{sec/}{two} \\input{three}",
        )
        .expect("write");
        std::fs::write(dir.join("ch/sec/two.tex"), "TWO").expect("write");
        std::fs::write(dir.join("ch/three.tex"), "THREE").expect("write");
        std::fs::write(
            dir.join("ch/part.tex"),
            "\\documentclass[../main]{subfiles}\n\\begin{document}\nBODY \\subfile{sec/two}\n\\end{document}\n",
        )
        .expect("write");
        let (t, missing) = inline_inputs(
            "\\import{ch/}{one} \\subfile{ch/part}",
            &SearchDirs::single(&dir),
        );
        assert!(missing.is_empty(), "{missing:?}");
        // an imported file's directory joins the graphics path (D-240)
        assert!(t.contains("\\graphicspath{{ch/sec/}}"), "{t}");
        let t: String = t
            .lines()
            .map(|l| l.split("\\graphicspath").next().unwrap_or(""))
            .collect();
        assert!(t.contains("ONE TWO") && t.contains("THREE"), "{t}");
        assert!(
            t.contains("BODY TWO") && !t.contains("documentclass"),
            "{t}"
        );
    }
}
