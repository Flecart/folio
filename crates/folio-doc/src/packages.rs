//! Native package modules (SPEC §5.8, ADR-0002).
//!
//! A package is a Rust value implementing [`Package`]. Loading it (`\usepackage`)
//! records its options in the document [`Settings`]; the command semantics a package
//! adds live in the builder and the typesetter, keyed by the package's presence. There
//! is no general `.sty` interpretation: a package without a module is executed in the
//! class-author subset ([`splice_packages`], §5.8) when its file is found, and ignored
//! with a warning otherwise.

use crate::build::BuilderAccess;
use crate::tree::{BoxKind, FontDecl, LengthExpr, Node, Settings, Size};
use folio_syntax::ast::Command;
use std::collections::BTreeMap;

/// A native package module.
pub trait Package: std::fmt::Debug {
    /// The package name (`geometry`).
    fn name(&self) -> &'static str;
    /// Applies the package's options to the settings.
    fn load(&self, options: &[String], settings: &mut Settings);
}

/// A package whose only effect is to exist (its commands are built in).
#[derive(Debug)]
struct Builtin(&'static str);

impl Package for Builtin {
    fn name(&self) -> &'static str {
        self.0
    }
    fn load(&self, _: &[String], _: &mut Settings) {}
}

#[derive(Debug)]
struct Lmodern;

impl Package for Lmodern {
    fn name(&self) -> &'static str {
        "lmodern"
    }
    fn load(&self, _: &[String], s: &mut Settings) {
        s.lmodern = true;
    }
}

/// PSNFSS font packages (SPEC §5.3): they set `\rmdefault`, `\sfdefault`,
/// `\ttdefault` (the families of the text font commands).
#[derive(Clone, Debug)]
struct Psnfss {
    name: &'static str,
    rm: Option<&'static str>,
    sf: Option<&'static str>,
    tt: Option<&'static str>,
}

impl Package for Psnfss {
    fn name(&self) -> &'static str {
        self.name
    }
    fn load(&self, options: &[String], s: &mut Settings) {
        for (key, v) in [
            ("rmdefault", self.rm),
            ("sfdefault", self.sf),
            ("ttdefault", self.tt),
        ] {
            if let Some(v) = v {
                s.names.insert(key.to_string(), v.to_string());
            }
        }
        if self.name == "helvet" {
            // `scaled` (0.95) or `scaled=f` sets \Hv@scale for t1phv.fd
            for o in options {
                let o = o.trim();
                if o == "scaled" {
                    s.names.insert("Hv@scale".into(), "0.95".into());
                } else if let Some(f) = o.strip_prefix("scaled=") {
                    s.names.insert("Hv@scale".into(), f.trim().to_string());
                }
            }
        }
    }
}

#[derive(Debug)]
struct Hyperref;

impl Package for Hyperref {
    fn name(&self) -> &'static str {
        "hyperref"
    }
    fn load(&self, _: &[String], s: &mut Settings) {
        s.hyperref = true;
    }
}

#[derive(Debug)]
struct Parskip;

impl Package for Parskip {
    fn name(&self) -> &'static str {
        "parskip"
    }
    fn load(&self, _: &[String], s: &mut Settings) {
        s.parskip = true;
    }
}

#[derive(Debug)]
struct Fancyhdr;

impl Package for Fancyhdr {
    fn name(&self) -> &'static str {
        "fancyhdr"
    }
    fn load(&self, _: &[String], s: &mut Settings) {
        // fancyhdr's defaults: \fancyhead[LE,RO]{\slshape\rightmark} etc. are only used
        // with \pagestyle{fancy}; start from its default head rule
        s.fancy.head_rule.get_or_insert_with(|| "0.4pt".into());
    }
}

/// The registry of native package modules.
#[derive(Debug)]
pub struct PackageRegistry {
    modules: BTreeMap<&'static str, Box<dyn Package>>,
}

impl Default for PackageRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl PackageRegistry {
    /// A module for every manifest package with
    /// [`module`](folio_syntax::manifest::PackageSpec::module) (§9.1 phase 1, plus no-op
    /// modules for packages whose commands are built in or whose effect is typographic
    /// fine-tuning).
    pub fn new() -> PackageRegistry {
        use folio_syntax::manifest::{Kind, PACKAGES};
        let modules = PACKAGES
            .iter()
            .filter(|p| p.kind == Kind::Package && p.module)
            .map(|p| {
                (
                    p.name,
                    special_module(p.name).unwrap_or_else(|| Box::new(Builtin(p.name))),
                )
            })
            .collect();
        PackageRegistry { modules }
    }

    /// Loads a package; `false` if there is no module for it.
    pub fn load(&self, name: &str, options: &[String], settings: &mut Settings) -> bool {
        match self.modules.get(name) {
            Some(m) => {
                m.load(options, settings);
                true
            }
            None => false,
        }
    }

    /// `true` if a module exists.
    pub fn has(&self, name: &str) -> bool {
        self.modules.contains_key(name)
    }
}

const fn psnfss(
    name: &'static str,
    rm: Option<&'static str>,
    sf: Option<&'static str>,
    tt: Option<&'static str>,
) -> Psnfss {
    Psnfss { name, rm, sf, tt }
}

/// The PSNFSS font packages with their `\rmdefault`, `\sfdefault`, `\ttdefault`.
const PSNFSS: &[Psnfss] = &[
    psnfss("times", Some("ptm"), Some("phv"), Some("pcr")),
    psnfss("mathptmx", Some("ptm"), None, None),
    psnfss("mathptm", Some("ptm"), None, None),
    psnfss("helvet", None, Some("phv"), None),
    psnfss("courier", None, None, Some("pcr")),
    psnfss("palatino", Some("ppl"), Some("phv"), Some("pcr")),
    psnfss("mathpazo", Some("ppl"), None, None),
    psnfss("newcent", Some("pnc"), Some("pag"), Some("pcr")),
    psnfss("bookman", Some("pbk"), Some("pag"), Some("pcr")),
    psnfss("charter", Some("bch"), None, None),
    psnfss("avant", None, Some("pag"), None),
];

type Ctor = fn() -> Box<dyn Package>;

/// The modules that do more than exist (their names are checked against the manifest).
const SPECIAL_MODULES: &[(&str, Ctor)] = &[
    ("lmodern", || Box::new(Lmodern)),
    ("hyperref", || Box::new(Hyperref)),
    ("parskip", || Box::new(Parskip)),
    ("fancyhdr", || Box::new(Fancyhdr)),
];

/// The module of a package with load-time behaviour; `None` for a [`Builtin`].
fn special_module(name: &str) -> Option<Box<dyn Package>> {
    if let Some(p) = PSNFSS.iter().find(|p| p.name == name) {
        return Some(Box::new(p.clone()));
    }
    SPECIAL_MODULES
        .iter()
        .find(|m| m.0 == name)
        .map(|m| (m.1)())
}

// ------------------------------------------------------------------ class-author subset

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
    splice_packages_mapped(text, dirs, find, mode, &mut crate::origin::Stage::default())
}

/// [`splice_packages`], recording in `stage` which runs of the result are copies of
/// `text` (SPEC §9.4); the rewritten `\usepackage`s and the package texts are generated.
pub fn splice_packages_mapped(
    text: &str,
    dirs: &crate::SearchDirs,
    find: &dyn Fn(&str) -> Option<std::path::PathBuf>,
    mode: SpliceMode,
    stage: &mut crate::origin::Stage,
) -> (String, Vec<SplicedPackage>) {
    if mode == SpliceMode::None {
        stage.copy_prev(0, text.len(), 0);
        return (text.to_string(), Vec::new());
    }
    let none = |_: &str| None;
    let find: &dyn Fn(&str) -> Option<std::path::PathBuf> = if mode == SpliceMode::LocalOnly {
        &none
    } else {
        find
    };
    let mut done = Vec::new();
    let mut budget = 8usize << 20;
    let out = splice_rec(
        text,
        dirs,
        find,
        &mut done,
        0,
        false,
        &mut budget,
        Some(stage),
    );
    (out, done)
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

#[allow(clippy::too_many_arguments)]
fn splice_rec(
    text: &str,
    dirs: &crate::SearchDirs,
    find: &dyn Fn(&str) -> Option<std::path::PathBuf>,
    done: &mut Vec<SplicedPackage>,
    depth: u32,
    in_class: bool,
    budget: &mut usize,
    mut stage: Option<&mut crate::origin::Stage>,
) -> String {
    if depth > 10
        || !(text.contains("package") || text.contains("Package") || text.contains("class"))
    {
        if let Some(st) = stage {
            st.copy_prev(0, text.len(), 0);
        }
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    // the current verbatim run: (start in `out`, start in `text`)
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
        if let Some(st) = stage.as_deref_mut() {
            st.copy_prev(run.0, out.len() - run.0, run.1);
        }
        let kw = if in_class && kw == "\\LoadClass" {
            "\\documentclass"
        } else {
            kw
        };
        let mut native = Vec::new();
        let mut spliced = String::new();
        for name in &u.names {
            let stem = name.rsplit('/').next().unwrap_or(name).to_string();
            if is_native(&stem) {
                native.push(name.clone());
                continue;
            }
            if done.iter().any(|d| d.name == stem) {
                continue;
            }
            let ext = if u.class { "cls" } else { "sty" };
            let file = format!("{name}.{ext}");
            let (path, is_local) = if let Some(local) = dirs.find(&[&file]) {
                (Some(local), true)
            } else {
                (find(&file), false)
            };
            let Some(path) = path else {
                native.push(name.clone());
                continue;
            };
            let Ok(bytes) = std::fs::read(&path) else {
                native.push(name.clone());
                continue;
            };
            if bytes.len() > (1 << 20) || bytes.len() > *budget {
                native.push(name.clone());
                continue;
            }
            *budget -= bytes.len();
            done.push(SplicedPackage {
                name: stem.clone(),
                path,
                local: is_local,
            });
            let body = String::from_utf8_lossy(&bytes).into_owned();
            let body = package_text(&body);
            if unsafe_package_text(body) {
                // outside the subset as a whole: ignored, as without a file
                done.pop();
                native.push(name.clone());
                continue;
            }
            let inner = splice_rec(body, dirs, find, done, depth + 1, u.class, budget, None);
            spliced.push_str(&format!("\\FolioPackage{{{stem}}}{{{}}}%\n", u.opts.trim()));
            spliced.push_str(&inner);
            spliced.push_str(&format!("\n\\FolioEndPackage{{{stem}}}"));
        }
        if u.class && !native.is_empty() {
            out.push_str(&text[i..u.end]);
        } else if !native.is_empty() {
            let opts = if u.opts.trim().is_empty() {
                String::new()
            } else {
                format!("[{}]", u.opts)
            };
            out.push_str(&format!("{kw}{opts}{{{}}}", native.join(",")));
        }
        out.push_str(&spliced);
        i = u.end;
        run = (out.len(), i);
    }
    if let Some(st) = stage {
        st.copy_prev(run.0, out.len() - run.0, run.1);
    }
    out
}

// ------------------------------------------------------------------ siunitx

fn unit_symbol(u: &str) -> Option<&'static str> {
    Some(match u {
        "metre" | "meter" => "m",
        "second" => "s",
        "kilogram" => "kg",
        "gram" => "g",
        "kelvin" => "K",
        "ampere" => "A",
        "mole" => "mol",
        "candela" => "cd",
        "newton" => "N",
        "joule" => "J",
        "watt" => "W",
        "pascal" => "Pa",
        "hertz" => "Hz",
        "volt" => "V",
        "ohm" => "Ω",
        "coulomb" => "C",
        "litre" | "liter" => "L",
        "hour" => "h",
        "minute" => "min",
        "electronvolt" => "eV",
        "byte" => "B",
        "bit" => "bit",
        "percent" => "%",
        "radian" => "rad",
        "tesla" => "T",
        "farad" => "F",
        "henry" => "H",
        "weber" => "Wb",
        "lumen" => "lm",
        "lux" => "lx",
        "becquerel" => "Bq",
        "siemens" => "S",
        _ => return None,
    })
}

fn prefix_symbol(p: &str) -> Option<&'static str> {
    Some(match p {
        "kilo" => "k",
        "mega" => "M",
        "giga" => "G",
        "tera" => "T",
        "milli" => "m",
        "micro" => "µ",
        "nano" => "n",
        "pico" => "p",
        "femto" => "f",
        "centi" => "c",
        "deci" => "d",
        "hecto" => "h",
        _ => return None,
    })
}

/// A superscript as siunitx sets it (`$^{..}$`: raised by `sup2`, then `\scriptspace`).
fn sup_nodes(body: Vec<Node>) -> Node {
    let mut v = vec![Node::Font(FontDecl::Size(Size::Script))];
    v.extend(body);
    Node::Group(vec![
        Node::Box {
            kind: BoxKind::Raise(LengthExpr("0.363em".into())),
            body: v,
        },
        Node::Kern(LengthExpr("0.5pt".into())),
    ])
}

fn sup(s: &str) -> Node {
    sup_nodes(vec![Node::Text(s.into())])
}

fn degree() -> Node {
    sup_nodes(vec![Node::Symbol {
        font: "cmsy",
        code: 14,
    }])
}

fn prime(n: usize) -> Node {
    sup_nodes(
        (0..n)
            .map(|_| Node::Symbol {
                font: "cmsy",
                code: 48,
            })
            .collect(),
    )
}

fn minus() -> Node {
    Node::Symbol {
        font: "cmsy",
        code: 0,
    }
}

fn thin() -> Node {
    Node::Kern(LengthExpr("0.16667em".into()))
}

fn medsp() -> Node {
    Node::Kern(LengthExpr("0.22222em".into()))
}

/// Formats a siunitx number (`12345.6789`, `1.23e-7`, `3.14+-0.01`).
pub fn format_number(s: &str) -> Vec<Node> {
    let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    let mut out = Vec::new();
    if let Some((a, b)) = s.split_once("+-") {
        out.extend(format_number(a));
        out.push(medsp());
        out.push(Node::Symbol {
            font: "cmsy",
            code: 6,
        });
        out.push(medsp());
        out.extend(format_number(b));
        return out;
    }
    let (mant, exp) = match s.find(['e', 'E']) {
        Some(i) => (&s[..i], Some(&s[i + 1..])),
        None => (s.as_str(), None),
    };
    let (neg, mant) = match mant.strip_prefix('-') {
        Some(m) => (true, m),
        None => (false, mant.strip_prefix('+').unwrap_or(mant)),
    };
    if neg {
        out.push(minus());
    }
    let (int, frac) = mant.split_once('.').unwrap_or((mant, ""));
    let mut grouped = String::new();
    if int.len() >= 5 {
        let digits: Vec<char> = int.chars().collect();
        let first = digits.len() % 3;
        let mut parts = Vec::new();
        if first > 0 {
            parts.push(digits[..first].iter().collect::<String>());
        }
        for ch in digits[first..].chunks(3) {
            parts.push(ch.iter().collect());
        }
        for (i, p) in parts.iter().enumerate() {
            if i > 0 {
                out.push(Node::Text(std::mem::take(&mut grouped)));
                out.push(thin());
            }
            grouped.push_str(p);
        }
    } else {
        grouped.push_str(int);
    }
    if !frac.is_empty() {
        grouped.push('.');
        grouped.push_str(frac);
    }
    if !grouped.is_empty() {
        out.push(Node::Text(grouped));
    }
    if let Some(e) = exp {
        if mant == "1" && frac.is_empty() && e.trim_start_matches('+') == "0" {
            return out;
        }
        out.push(medsp());
        out.push(Node::Symbol {
            font: "cmsy",
            code: 2,
        });
        out.push(medsp());
        out.push(Node::Text("10".into()));
        let e = e.strip_prefix('+').unwrap_or(e);
        let mut body = Vec::new();
        if let Some(rest) = e.strip_prefix('-') {
            body.push(minus());
            body.push(Node::Text(rest.to_string()));
        } else {
            body.push(Node::Text(e.to_string()));
        }
        out.push(sup_nodes(body));
    }
    out
}

/// Formats a siunitx unit (`\metre\per\second\squared`) with `per-mode=symbol`.
pub fn format_unit(src: &str) -> Vec<Node> {
    let toks: Vec<&str> = src
        .split('\\')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .collect();
    let mut out: Vec<Node> = Vec::new();
    let mut prefix = String::new();
    let mut per = false;
    let mut first = true;
    let mut pending_per = false;
    let mut i = 0;
    while i < toks.len() {
        let t = toks[i];
        let t_name = t.trim_matches(|c: char| !c.is_ascii_alphabetic());
        if let Some(p) = prefix_symbol(t_name) {
            prefix.push_str(p);
        } else if t_name == "per" {
            pending_per = true;
        } else if t_name == "squared" || t_name == "cubed" {
            out.push(sup(if t_name == "squared" { "2" } else { "3" }));
        } else if t_name == "degreeCelsius" || t_name == "celsius" {
            if !first {
                out.push(thin());
            }
            out.push(degree());
            out.push(Node::Text("C".into()));
            first = false;
        } else if let Some(u) = unit_symbol(t_name) {
            if pending_per {
                out.push(Node::Text("/".into()));
                per = true;
                pending_per = false;
            } else if !first {
                out.push(thin());
            }
            out.push(Node::Text(format!("{prefix}{u}")));
            prefix.clear();
            first = false;
        } else if !t_name.is_empty() {
            if !first {
                out.push(thin());
            }
            out.push(Node::Text(t_name.to_string()));
            first = false;
        }
        i += 1;
    }
    let _ = per;
    out
}

/// Builds the nodes of a siunitx command.
pub(crate) fn siunitx(b: &dyn BuilderAccess, name: &str, c: &Command) -> Vec<Node> {
    let args: Vec<String> = c
        .args
        .iter()
        .filter(|a| matches!(a.shape, folio_syntax::ast::ArgShape::Brace))
        .filter_map(|a| b.text_of(Some(a)))
        .collect();
    let g = |i: usize| args.get(i).cloned().unwrap_or_default();
    let mut out = Vec::new();
    match name {
        "num" => out.extend(format_number(&g(0))),
        "SI" | "qty" => {
            out.extend(format_number(&g(0)));
            out.push(thin());
            out.extend(format_unit(&g(1)));
        }
        "si" | "unit" => out.extend(format_unit(&g(0))),
        "qtyrange" | "SIrange" | "numrange" => {
            let unit = if name == "numrange" { None } else { Some(g(2)) };
            out.extend(format_number(&g(0)));
            if let Some(u) = &unit {
                out.push(thin());
                out.extend(format_unit(u));
            }
            out.push(Node::Space);
            out.push(Node::Text("to".into()));
            out.push(Node::Space);
            out.extend(format_number(&g(1)));
            if let Some(u) = &unit {
                out.push(thin());
                out.extend(format_unit(u));
            }
        }
        "numlist" => {
            let items: Vec<String> = g(0).split(';').map(|s| s.trim().to_string()).collect();
            for (i, it) in items.iter().enumerate() {
                if i > 0 {
                    if i + 1 == items.len() {
                        out.push(Node::Space);
                        out.push(Node::Text("and".into()));
                        out.push(Node::Space);
                    } else {
                        out.push(Node::Text(",".into()));
                        out.push(Node::Space);
                    }
                }
                out.extend(format_number(it));
            }
        }
        "ang" => {
            let parts: Vec<String> = g(0).split(';').map(|s| s.trim().to_string()).collect();
            for (i, p) in parts.iter().enumerate().take(3) {
                if p.is_empty() {
                    continue;
                }
                out.extend(format_number(p));
                out.push(match i {
                    0 => degree(),
                    1 => prime(1),
                    _ => prime(2),
                });
            }
        }
        "complexnum" => {
            let s = g(0);
            if let Some(p) = s.rfind(['+', '-']).filter(|&p| p > 0) {
                out.extend(format_number(&s[..p]));
                out.push(medsp());
                if &s[p..=p] == "+" {
                    out.push(Node::Text("+".into()));
                } else {
                    out.push(minus());
                }
                out.push(medsp());
                out.push(Node::Text(s[p + 1..].to_string()));
            } else {
                out.push(Node::Text(s));
            }
        }
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s9_1_siunitx_number_grouping() {
        let n = format_number("12345.6789");
        assert_eq!(n[0], Node::Text("12".into()));
        assert_eq!(n[2], Node::Text("345.6789".into()));
        let u = format_unit("\\metre\\per\\second\\squared");
        assert_eq!(u[0], Node::Text("m".into()));
        assert_eq!(u[1], Node::Text("/".into()));
        assert_eq!(u[2], Node::Text("s".into()));
    }

    #[test]
    fn s5_8_registry_knows_corpus_packages() {
        let r = PackageRegistry::new();
        assert!(r.has("geometry") && r.has("hyperref") && r.has("enumitem"));
        assert!(!r.has("pgfplots"));
    }

    #[test]
    fn s5_8_registry_matches_the_manifest() {
        use folio_syntax::manifest::{lookup, Kind, PACKAGES};
        let r = PackageRegistry::new();
        for p in PACKAGES {
            assert_eq!(
                r.has(p.name),
                p.kind == Kind::Package && p.module,
                "{}",
                p.name
            );
        }
        for name in SPECIAL_MODULES
            .iter()
            .map(|m| m.0)
            .chain(PSNFSS.iter().map(|p| p.name))
        {
            assert!(
                lookup(name).is_some_and(|p| p.module),
                "{name} needs a manifest module"
            );
            assert!(special_module(name).is_some(), "{name}");
        }
        // native names are never executed by the class-author loader
        assert!(is_native("tcolorbox") && is_native("lineno") && is_native("memoir"));
        assert!(!is_native("neurips_2026"));
    }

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
}
