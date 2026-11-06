//! siunitx (SPEC §9.1): numbers and units.

use crate::build::BuilderAccess;
use crate::tree::{BoxKind, FontDecl, LengthExpr, Node, Size};
use folio_syntax::ast::Command;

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
}
