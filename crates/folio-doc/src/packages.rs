//! Native package modules (SPEC §5.8, ADR-0002).
//!
//! A package is a Rust value implementing [`Package`]. Loading it (`\usepackage`)
//! records its options in the document [`Settings`]; the command semantics a package
//! adds live in the builder and the typesetter, keyed by the package's presence. There
//! is no `.sty` interpretation: a package without a module produces a warning and is
//! ignored, and the §3.3 fallback keeps the rest of the document compiling.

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
    /// All built-in modules (§9.1 phase 1, plus no-op modules for packages whose
    /// effect is typographic fine-tuning).
    pub fn new() -> PackageRegistry {
        let mut modules: BTreeMap<&'static str, Box<dyn Package>> = BTreeMap::new();
        for name in [
            "amsmath",
            "amssymb",
            "amsthm",
            "amsfonts",
            "amstext",
            "amsbsy",
            "amsopn",
            "graphicx",
            "graphics",
            "geometry",
            "xcolor",
            "color",
            "inputenc",
            "fontenc",
            "babel",
            "enumitem",
            "booktabs",
            "array",
            "tabularx",
            "multirow",
            "longtable",
            "caption",
            "subcaption",
            "subfig",
            "float",
            "url",
            "footmisc",
            "setspace",
            "natbib",
            "cleveref",
            "siunitx",
            "textcomp",
            "makeidx",
            "multicol",
            "listings",
            "lastpage",
            "mathtools",
            "ifthen",
            "xparse",
            "calc",
            "etoolbox",
            "titlesec",
            "microtype",
            "csquotes",
            "upgreek",
            "bm",
            "verbatim",
            "xspace",
            "dcolumn",
            "fixltx2e",
            "latexsym",
            "amscd",
            "ragged2e",
            "afterpage",
            "placeins",
            "wrapfig",
            "nameref",
            "bookmark",
            "keyval",
            "kvoptions",
            "fontawesome",
            "eurosym",
        ] {
            modules.insert(name, Box::new(Builtin(name)));
        }
        modules.insert("lmodern", Box::new(Lmodern));
        modules.insert("hyperref", Box::new(Hyperref));
        modules.insert("parskip", Box::new(Parskip));
        modules.insert("fancyhdr", Box::new(Fancyhdr));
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

fn sup(s: &str) -> Node {
    Node::Box {
        kind: BoxKind::Raise(LengthExpr("0.45em".into())),
        body: vec![
            Node::Font(FontDecl::Size(Size::Script)),
            Node::Text(s.into()),
        ],
    }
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
        let mut sup_nodes = vec![Node::Font(FontDecl::Size(Size::Script))];
        if let Some(rest) = e.strip_prefix('-') {
            sup_nodes.push(minus());
            sup_nodes.push(Node::Text(rest.to_string()));
        } else {
            sup_nodes.push(Node::Text(e.to_string()));
        }
        out.push(Node::Box {
            kind: BoxKind::Raise(LengthExpr("0.45em".into())),
            body: sup_nodes,
        });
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
            out.push(Node::Box {
                kind: BoxKind::Raise(LengthExpr("0pt".into())),
                body: vec![Node::Symbol {
                    font: "cmsy",
                    code: 14,
                }],
            });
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
            let marks = [
                Node::Symbol {
                    font: "cmsy",
                    code: 14,
                },
                Node::Symbol {
                    font: "cmsy",
                    code: 48,
                },
                Node::Text("\u{2033}".into()),
            ];
            for (i, p) in parts.iter().enumerate().take(3) {
                if p.is_empty() {
                    continue;
                }
                out.extend(format_number(p));
                let m = if i == 2 {
                    vec![
                        Node::Symbol {
                            font: "cmsy",
                            code: 48,
                        },
                        Node::Symbol {
                            font: "cmsy",
                            code: 48,
                        },
                    ]
                } else {
                    vec![marks[i].clone()]
                };
                out.push(Node::Box {
                    kind: BoxKind::Raise(LengthExpr("0pt".into())),
                    body: m,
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
        assert!(!r.has("tikz"));
    }
}
