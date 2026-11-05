//! Parsing literal dimensions and glue (SPEC §4.5): `1.5pt`, `-2 mm`, `0.5\textwidth`,
//! `1em plus 1fil minus 2pt`. Expressions (`\dimexpr`, `calc`) are left unparsed.

use crate::ast::{Ast, Dimen, Glue, NodeId, NodeKind, Unit};

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Word(String),
    Reg(crate::ast::Sym),
}

fn tokens(ast: &Ast, ids: &[NodeId]) -> Option<Vec<Tok>> {
    let mut out = Vec::new();
    let mut text = String::new();
    for &id in ids {
        match ast.kind(id) {
            NodeKind::Text(t) => text.push_str(ast.str(*t)),
            NodeKind::Space => text.push(' '),
            NodeKind::Command(c) if c.args.is_empty() => {
                split_words(&text, &mut out);
                text.clear();
                out.push(Tok::Reg(c.name));
            }
            NodeKind::Group(g) => {
                split_words(&text, &mut out);
                text.clear();
                out.extend(tokens(ast, g)?);
            }
            _ => return None,
        }
    }
    split_words(&text, &mut out);
    Some(out)
}

/// Splits text into number and letter words (`1.5pt` → `1.5`, `pt`).
fn split_words(text: &str, out: &mut Vec<Tok>) {
    let mut cur = String::new();
    let mut cur_num = false;
    for c in text.chars() {
        if c.is_whitespace() {
            if !cur.is_empty() {
                out.push(Tok::Word(std::mem::take(&mut cur)));
            }
            continue;
        }
        let num = c.is_ascii_digit() || c == '.' || c == ',' || c == '-' || c == '+';
        if !cur.is_empty() && num != cur_num {
            out.push(Tok::Word(std::mem::take(&mut cur)));
        }
        cur_num = num;
        cur.push(c);
    }
    if !cur.is_empty() {
        out.push(Tok::Word(cur));
    }
}

fn parse_factor(s: &str) -> Option<i64> {
    let mut neg = false;
    let mut rest = s;
    while let Some(r) = rest.strip_prefix(['-', '+']) {
        if s.as_bytes()[s.len() - rest.len()] == b'-' {
            neg = !neg;
        }
        rest = r;
    }
    if rest.is_empty() {
        return Some(if neg { -65536 } else { 65536 });
    }
    let rest = rest.replace(',', ".");
    let (int, frac) = rest.split_once('.').unwrap_or((&rest, ""));
    if int.is_empty() && frac.is_empty() {
        return None;
    }
    let i: i64 = if int.is_empty() { 0 } else { int.parse().ok()? };
    let mut f: i64 = 0;
    let mut scale: i64 = 1;
    for d in frac.chars().take(9) {
        f = f * 10 + i64::from(d.to_digit(10)?);
        scale *= 10;
    }
    let v = i
        .checked_mul(65536)?
        .checked_add((f * 65536 + scale / 2) / scale)?;
    Some(if neg { -v } else { v })
}

fn unit(word: &str) -> Option<Unit> {
    Some(match word.to_ascii_lowercase().as_str() {
        "pt" => Unit::Pt,
        "bp" => Unit::Bp,
        "mm" => Unit::Mm,
        "cm" => Unit::Cm,
        "in" => Unit::In,
        "pc" => Unit::Pc,
        "dd" => Unit::Dd,
        "cc" => Unit::Cc,
        "sp" => Unit::Sp,
        "em" => Unit::Em,
        "ex" => Unit::Ex,
        "mu" => Unit::Mu,
        "fil" => Unit::Fil(1),
        "fill" => Unit::Fil(2),
        "filll" => Unit::Fil(3),
        _ => return None,
    })
}

fn dimen(toks: &[Tok], i: &mut usize) -> Option<Dimen> {
    let factor = match toks.get(*i) {
        Some(Tok::Word(w))
            if w.starts_with(|c: char| {
                c.is_ascii_digit() || matches!(c, '.' | ',' | '-' | '+')
            }) =>
        {
            *i += 1;
            parse_factor(w)?
        }
        _ => 65536,
    };
    let u = match toks.get(*i)? {
        Tok::Reg(r) => Unit::Register(*r),
        Tok::Word(w) => {
            let w = w.strip_prefix("true").unwrap_or(w);
            unit(w)?
        }
    };
    *i += 1;
    Some(Dimen { factor, unit: u })
}

/// Parses a literal glue value from expanded nodes.
pub(crate) fn parse_glue(ast: &Ast, ids: &[NodeId]) -> Option<Glue> {
    let toks = tokens(ast, ids)?;
    let mut i = 0;
    let natural = dimen(&toks, &mut i)?;
    let mut stretch = None;
    let mut shrink = None;
    while i < toks.len() {
        match &toks[i] {
            Tok::Word(w) if w.eq_ignore_ascii_case("plus") && stretch.is_none() => {
                i += 1;
                stretch = Some(dimen(&toks, &mut i)?);
            }
            Tok::Word(w) if w.eq_ignore_ascii_case("minus") && shrink.is_none() => {
                i += 1;
                shrink = Some(dimen(&toks, &mut i)?);
            }
            _ => return None,
        }
    }
    Some(Glue {
        natural,
        stretch,
        shrink,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s4_5_factors() {
        assert_eq!(parse_factor("1.5"), Some(98304));
        assert_eq!(parse_factor("-2"), Some(-131_072));
        assert_eq!(parse_factor(".5"), Some(32768));
        assert_eq!(parse_factor("-"), Some(-65536));
        assert_eq!(parse_factor("x"), None);
    }
}
