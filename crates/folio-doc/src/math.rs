//! The math adapter (SPEC §5.6): turns math sub-ASTs into layout material.
//!
//! The Appendix G implementation lives in `folio-math`. Until it is wired in, this
//! module provides a simple placeholder layout: atoms are set in the right fonts with
//! TeX's inter-atom spacing (text style), scripts are raised and lowered in the script
//! size, fractions are stacked. It produces the right characters (so text extraction
//! works) and plausible dimensions.

use crate::typeset::{hbox_nat, vbox_nat, Engine};
use folio_layout::{BoxNode, FontId, Glue, Glyph, Node as LNode, NodeList, Rule, Scaled};
use folio_syntax::ast::{ArgValue, AtomClass, MathDelim};
use folio_syntax::{NodeId, NodeKind};

/// Per-document math state: the `folio-math` font sets, by text size.
#[derive(Debug, Default)]
pub struct MathCtx {
    fonts: std::collections::BTreeMap<i32, Option<folio_math::MathFonts>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mf {
    Rm,
    Mi,
    Sy,
    Ex,
    Bb,
    Bf,
}

fn symbol(name: &str) -> Option<(Mf, u16, AtomClass)> {
    use AtomClass::{Bin, Close, Inner, Op, Open, Ord, Punct, Rel};
    Some(match name {
        "alpha" => (Mf::Mi, 11, Ord),
        "beta" => (Mf::Mi, 12, Ord),
        "gamma" => (Mf::Mi, 13, Ord),
        "delta" => (Mf::Mi, 14, Ord),
        "epsilon" => (Mf::Mi, 15, Ord),
        "zeta" => (Mf::Mi, 16, Ord),
        "eta" => (Mf::Mi, 17, Ord),
        "theta" => (Mf::Mi, 18, Ord),
        "iota" => (Mf::Mi, 19, Ord),
        "kappa" => (Mf::Mi, 20, Ord),
        "lambda" => (Mf::Mi, 21, Ord),
        "mu" => (Mf::Mi, 22, Ord),
        "nu" => (Mf::Mi, 23, Ord),
        "xi" => (Mf::Mi, 24, Ord),
        "pi" => (Mf::Mi, 25, Ord),
        "rho" => (Mf::Mi, 26, Ord),
        "sigma" => (Mf::Mi, 27, Ord),
        "tau" => (Mf::Mi, 28, Ord),
        "upsilon" => (Mf::Mi, 29, Ord),
        "phi" => (Mf::Mi, 30, Ord),
        "chi" => (Mf::Mi, 31, Ord),
        "psi" => (Mf::Mi, 32, Ord),
        "omega" => (Mf::Mi, 33, Ord),
        "varepsilon" => (Mf::Mi, 34, Ord),
        "vartheta" => (Mf::Mi, 35, Ord),
        "varphi" => (Mf::Mi, 39, Ord),
        "partial" => (Mf::Mi, 64, Ord),
        "ell" => (Mf::Mi, 96, Ord),
        "star" => (Mf::Mi, 63, Bin),
        "Gamma" => (Mf::Rm, 0, Ord),
        "Delta" => (Mf::Rm, 1, Ord),
        "Theta" => (Mf::Rm, 2, Ord),
        "Lambda" => (Mf::Rm, 3, Ord),
        "Xi" => (Mf::Rm, 4, Ord),
        "Pi" => (Mf::Rm, 5, Ord),
        "Sigma" => (Mf::Rm, 6, Ord),
        "Phi" => (Mf::Rm, 8, Ord),
        "Psi" => (Mf::Rm, 9, Ord),
        "Omega" => (Mf::Rm, 10, Ord),
        "cdot" => (Mf::Sy, 1, Bin),
        "times" => (Mf::Sy, 2, Bin),
        "ast" => (Mf::Sy, 3, Bin),
        "div" => (Mf::Sy, 4, Bin),
        "pm" => (Mf::Sy, 6, Bin),
        "mp" => (Mf::Sy, 7, Bin),
        "circ" => (Mf::Sy, 14, Bin),
        "bullet" => (Mf::Sy, 15, Bin),
        "equiv" => (Mf::Sy, 17, Rel),
        "subseteq" => (Mf::Sy, 18, Rel),
        "supseteq" => (Mf::Sy, 19, Rel),
        "leq" | "le" => (Mf::Sy, 20, Rel),
        "geq" | "ge" => (Mf::Sy, 21, Rel),
        "sim" => (Mf::Sy, 24, Rel),
        "approx" => (Mf::Sy, 25, Rel),
        "subset" => (Mf::Sy, 26, Rel),
        "supset" => (Mf::Sy, 27, Rel),
        "ll" => (Mf::Sy, 28, Rel),
        "gg" => (Mf::Sy, 29, Rel),
        "leftarrow" | "gets" => (Mf::Sy, 32, Rel),
        "rightarrow" | "to" => (Mf::Sy, 33, Rel),
        "leftrightarrow" => (Mf::Sy, 36, Rel),
        "Leftarrow" => (Mf::Sy, 40, Rel),
        "Rightarrow" | "implies" => (Mf::Sy, 41, Rel),
        "Leftrightarrow" | "iff" => (Mf::Sy, 44, Rel),
        "propto" => (Mf::Sy, 47, Rel),
        "prime" => (Mf::Sy, 48, Ord),
        "infty" => (Mf::Sy, 49, Ord),
        "in" => (Mf::Sy, 50, Rel),
        "ni" => (Mf::Sy, 51, Rel),
        "forall" => (Mf::Sy, 56, Ord),
        "exists" => (Mf::Sy, 57, Ord),
        "neg" | "lnot" => (Mf::Sy, 58, Ord),
        "emptyset" => (Mf::Sy, 59, Ord),
        "cup" => (Mf::Sy, 91, Bin),
        "cap" => (Mf::Sy, 92, Bin),
        "wedge" | "land" => (Mf::Sy, 94, Bin),
        "vee" | "lor" => (Mf::Sy, 95, Bin),
        "langle" => (Mf::Sy, 104, Open),
        "rangle" => (Mf::Sy, 105, Close),
        "vert" | "mid" => (Mf::Sy, 106, Ord),
        "Vert" | "|" | "parallel" => (Mf::Sy, 107, Ord),
        "lVert" => (Mf::Sy, 107, Open),
        "rVert" => (Mf::Sy, 107, Close),
        "{" | "lbrace" => (Mf::Sy, 102, Open),
        "}" | "rbrace" => (Mf::Sy, 103, Close),
        "nabla" => (Mf::Sy, 114, Ord),
        "mapsto" => (Mf::Sy, 33, Rel),
        "cong" => (Mf::Sy, 25, Rel),
        "neq" | "ne" => (Mf::Sy, 54, Rel),
        "sum" => (Mf::Ex, 80, Op),
        "prod" => (Mf::Ex, 81, Op),
        "int" => (Mf::Ex, 82, Op),
        "oint" => (Mf::Ex, 72, Op),
        "bigcup" => (Mf::Ex, 83, Op),
        "bigcap" => (Mf::Ex, 84, Op),
        "ldots" | "dots" | "cdots" => (Mf::Mi, 58, Inner),
        "varnothing" => (Mf::Bb, 63, Ord),
        "subsetneq" => (Mf::Bb, 40, Rel),
        "nsubseteq" => (Mf::Bb, 42, Rel),
        "leqslant" => (Mf::Bb, 54, Rel),
        "geqslant" => (Mf::Bb, 62, Rel),
        "colon" => (Mf::Rm, 58, Punct),
        _ => return None,
    })
}

/// A math symbol as a text-mode glyph (font family name, code), for labels and
/// index entries built outside the document's AST.
pub fn text_symbol(name: &str) -> Option<(&'static str, u16)> {
    let (f, c, _) = symbol(name)?;
    Some((
        match f {
            Mf::Rm => "cmr",
            Mf::Mi => "cmmi",
            Mf::Sy => "cmsy",
            Mf::Ex => "cmex",
            Mf::Bb => "msbm",
            Mf::Bf => "cmr",
        },
        c,
    ))
}

fn spacing(l: AtomClass, r: AtomClass) -> u8 {
    use AtomClass::{Bin, Close, Inner, Op, Open, Ord, Punct, Rel};
    match (l, r) {
        (Ord | Op | Close | Inner, Op) | (Op, Ord) => 1,
        (Ord | Op | Close | Inner, Inner) | (Inner, Ord | Open | Punct) => 1,
        (Punct, _) => 1,
        (Ord | Close | Inner, Bin) | (Bin, Ord | Op | Open | Inner) => 2,
        (Ord | Op | Close | Inner, Rel) | (Rel, Ord | Op | Open | Inner) => 3,
        _ => 0,
    }
}

struct Atom {
    class: AtomClass,
    nodes: NodeList,
}

impl Engine<'_> {
    fn mfont(&mut self, f: Mf, size: i32) -> Option<FontId> {
        let base = |s: i32, big: &str, mid: &str, small: &str| -> String {
            if s <= Scaled::pt(5).0 {
                small.to_string()
            } else if s <= Scaled::pt(8).0 {
                mid.to_string()
            } else {
                big.to_string()
            }
        };
        let name = match f {
            Mf::Rm => base(size, "cmr10", "cmr7", "cmr5"),
            Mf::Mi => base(size, "cmmi10", "cmmi7", "cmmi5"),
            Mf::Sy => base(size, "cmsy10", "cmsy7", "cmsy5"),
            Mf::Ex => "cmex10".to_string(),
            Mf::Bb => "msbm10".to_string(),
            Mf::Bf => base(size, "cmbx10", "cmbx7", "cmbx5"),
        };
        let size = if f == Mf::Ex {
            size.max(Scaled::pt(10).0)
        } else {
            size
        };
        self.raw_font(&name, size)
    }

    fn mglyph(&mut self, f: Mf, code: u16, size: i32) -> Option<LNode> {
        let id = self.mfont(f, size)?;
        let m = self.fonts.get(id).char(code)?;
        let g = Glyph {
            font: id,
            ch: code,
            width: m.width + m.italic,
            height: m.height,
            depth: m.depth,
        };
        Some(LNode::Glyph(g))
    }

    fn script_size(size: i32) -> i32 {
        if size >= Scaled::pt(10).0 {
            Scaled(size).xn_over_d(7, 10).0
        } else {
            Scaled(size).xn_over_d(5, 7).0
        }
    }

    fn math_list(&mut self, ids: &[NodeId], size: i32, font: Mf) -> NodeList {
        let atoms = self.atoms(ids, size, font);
        let mu = Scaled(size).div_int(18);
        let mut out = Vec::new();
        let mut prev: Option<AtomClass> = None;
        let n = atoms.len();
        for (i, mut a) in atoms.into_iter().enumerate() {
            if a.class == AtomClass::Bin
                && (prev.is_none()
                    || matches!(
                        prev,
                        Some(
                            AtomClass::Bin
                                | AtomClass::Op
                                | AtomClass::Rel
                                | AtomClass::Open
                                | AtomClass::Punct
                        )
                    )
                    || i + 1 == n)
            {
                a.class = AtomClass::Ord;
            }
            if let Some(p) = prev {
                let sp = spacing(p, a.class);
                let script = size < Scaled::pt(9).0;
                let g = match sp {
                    1 if !script || p == AtomClass::Op || a.class == AtomClass::Op => {
                        Some(Glue::fixed(mu.mul_int(3)))
                    }
                    2 if !script => Some(Glue::new(mu.mul_int(4), mu.mul_int(2), mu.mul_int(4))),
                    3 if !script => Some(Glue::new(mu.mul_int(5), mu.mul_int(5), Scaled::ZERO)),
                    _ => None,
                };
                if let Some(g) = g {
                    out.push(LNode::glue(g));
                }
            }
            prev = Some(a.class);
            out.extend(a.nodes);
        }
        out
    }

    #[allow(clippy::too_many_lines)]
    fn atoms(&mut self, ids: &[NodeId], size: i32, font: Mf) -> Vec<Atom> {
        let ast = self.ast;
        let mut out: Vec<Atom> = Vec::new();
        for &id in ids {
            match ast.kind(id) {
                NodeKind::MathChar { ch, class } => {
                    let (f, code) = match ch {
                        'a'..='z' | 'A'..='Z' => (
                            if font == Mf::Rm || font == Mf::Bf {
                                font
                            } else {
                                Mf::Mi
                            },
                            *ch as u16,
                        ),
                        '0'..='9' => (if font == Mf::Bf { Mf::Bf } else { Mf::Rm }, *ch as u16),
                        '-' => (Mf::Sy, 0),
                        '*' => (Mf::Sy, 3),
                        '<' => (Mf::Mi, 60),
                        '>' => (Mf::Mi, 62),
                        '/' => (Mf::Mi, 61),
                        ',' => (Mf::Mi, 59),
                        '.' => (Mf::Mi, 58),
                        '|' => (Mf::Sy, 106),
                        '\'' => (Mf::Sy, 48),
                        c => (Mf::Rm, *c as u16),
                    };
                    if let Some(n) = self.mglyph(f, code, size) {
                        out.push(Atom {
                            class: *class,
                            nodes: vec![n],
                        });
                    }
                }
                NodeKind::MathSymbol { name, class } => {
                    let nm = ast.str(*name);
                    let (f, code, cl) = symbol(nm).unwrap_or((Mf::Rm, 63, *class));
                    let mut nodes = Vec::new();
                    if matches!(nm, "ldots" | "dots" | "cdots") {
                        let (f2, c2) = if nm == "cdots" {
                            (Mf::Sy, 1)
                        } else {
                            (Mf::Mi, 58)
                        };
                        let th = Scaled(size).div_int(6);
                        for i in 0..3 {
                            if i > 0 {
                                nodes.push(LNode::kern(th));
                            }
                            if let Some(n) = self.mglyph(f2, c2, size) {
                                nodes.push(n);
                            }
                        }
                    } else if nm == "neq" || nm == "ne" {
                        if let (Some(a), Some(b)) =
                            (self.mglyph(Mf::Sy, 54, size), self.mglyph(Mf::Rm, 61, size))
                        {
                            let w = a.width();
                            nodes.push(a);
                            nodes.push(LNode::kern(-w));
                            nodes.push(b);
                        }
                    } else if let Some(n) = self.mglyph(f, code, size) {
                        nodes.push(n);
                    }
                    out.push(Atom { class: cl, nodes });
                }
                NodeKind::Group(g) => {
                    let l = self.math_list(g, size, font);
                    out.push(Atom {
                        class: AtomClass::Ord,
                        nodes: vec![hbox_nat(l).into_hlist()],
                    });
                }
                NodeKind::Text(t) => {
                    let s = ast.str(*t).to_string();
                    let b = self.math_text(&s, size, false);
                    out.push(Atom {
                        class: AtomClass::Ord,
                        nodes: vec![b.into_hlist()],
                    });
                }
                NodeKind::Scripts(s) => {
                    let (class, mut base) = match s.base {
                        Some(b) => {
                            let mut a = self.atoms(&[b], size, font);
                            match a.pop() {
                                Some(x) => (x.class, x.nodes),
                                None => (AtomClass::Ord, Vec::new()),
                            }
                        }
                        None => (AtomClass::Ord, Vec::new()),
                    };
                    let ss = Self::script_size(size);
                    let mut sup_list = Vec::new();
                    for _ in 0..s.primes {
                        if let Some(n) = self.mglyph(Mf::Sy, 48, ss) {
                            sup_list.push(n);
                        }
                    }
                    if let Some(sup) = &s.sup {
                        sup_list.extend(self.math_list(sup, ss, font));
                    }
                    let sub_list = s.sub.as_ref().map(|sub| self.math_list(sub, ss, font));
                    let sz = Scaled(size);
                    let up = sz.xn_over_d(412_892, 1_000_000);
                    let down = sz.xn_over_d(15, 100);
                    let supb = (!sup_list.is_empty()).then(|| hbox_nat(sup_list));
                    let subb = sub_list.map(hbox_nat);
                    match (supb, subb) {
                        (Some(mut a), Some(mut b)) => {
                            let w = a.width.max(b.width);
                            a.shift = -up;
                            b.shift = down.mul_int(2);
                            let aw = a.width;
                            base.push(a.into_hlist());
                            base.push(LNode::kern(-aw));
                            let bw = b.width;
                            base.push(b.into_hlist());
                            base.push(LNode::kern(w - bw));
                        }
                        (Some(mut a), None) => {
                            a.shift = -up;
                            base.push(a.into_hlist());
                        }
                        (None, Some(mut b)) => {
                            b.shift = down;
                            base.push(b.into_hlist());
                        }
                        (None, None) => {}
                    }
                    out.push(Atom { class, nodes: base });
                }
                NodeKind::LeftRight(lr) => {
                    let mut nodes = Vec::new();
                    let delim = |e: &mut Self, t: &str, size: i32| -> Option<LNode> {
                        let (f, c) = match t {
                            "(" => (Mf::Rm, 40),
                            ")" => (Mf::Rm, 41),
                            "[" => (Mf::Rm, 91),
                            "]" => (Mf::Rm, 93),
                            "|" | "\\vert" | "\\lvert" | "\\rvert" => (Mf::Sy, 106),
                            "\\|" | "\\Vert" | "\\lVert" | "\\rVert" => (Mf::Sy, 107),
                            "\\{" | "\\lbrace" => (Mf::Sy, 102),
                            "\\}" | "\\rbrace" => (Mf::Sy, 103),
                            "\\langle" => (Mf::Sy, 104),
                            "\\rangle" => (Mf::Sy, 105),
                            _ => return None,
                        };
                        e.mglyph(f, c, size)
                    };
                    let lt = ast.str(lr.left.text).to_string();
                    if let Some(n) = delim(self, &lt, size) {
                        nodes.push(n);
                    }
                    for (i, seg) in lr.segments.iter().enumerate() {
                        if i > 0 {
                            if let Some(m) = lr.middles.get(i - 1) {
                                let mt = ast.str(m.text).to_string();
                                if let Some(n) = delim(self, &mt, size) {
                                    nodes.push(n);
                                }
                            }
                        }
                        nodes.extend(self.math_list(seg, size, font));
                    }
                    if let Some(r) = &lr.right {
                        let rt = ast.str(r.text).to_string();
                        if let Some(n) = delim(self, &rt, size) {
                            nodes.push(n);
                        }
                    }
                    out.push(Atom {
                        class: AtomClass::Inner,
                        nodes,
                    });
                }
                NodeKind::Command(c) => {
                    let name = ast.str(c.name).to_string();
                    let arg = |i: usize| -> Vec<NodeId> {
                        match c.args.get(i).map(|a| &a.value) {
                            Some(ArgValue::Nodes(n)) => n.clone(),
                            _ => Vec::new(),
                        }
                    };
                    let last_arg = || -> Vec<NodeId> {
                        c.args
                            .iter()
                            .rev()
                            .find_map(|a| match &a.value {
                                ArgValue::Nodes(n) => Some(n.clone()),
                                _ => None,
                            })
                            .unwrap_or_default()
                    };
                    match name.as_str() {
                        "frac" | "dfrac" | "tfrac" | "binom" | "cfrac" => {
                            let fs = if name == "dfrac" {
                                size
                            } else {
                                Self::script_size(size)
                            };
                            let num = self.math_list(&arg(0), fs, font);
                            let den = self.math_list(&arg(1), fs, font);
                            let a = hbox_nat(num);
                            let b = hbox_nat(den);
                            let w = a.width.max(b.width);
                            let center = |x: BoxNode, w: Scaled| {
                                crate::typeset::hbox_to(
                                    vec![
                                        LNode::glue(Glue::fil()),
                                        x.into_hlist(),
                                        LNode::glue(Glue::fil()),
                                    ],
                                    w,
                                )
                            };
                            let mut v = vec![center(a, w).into_hlist(), LNode::kern(Scaled::pt(1))];
                            if name != "binom" {
                                v.push(LNode::Rule(Rule {
                                    width: None,
                                    height: Some(Scaled::from_decimal(0, "4")),
                                    depth: Some(Scaled::ZERO),
                                }));
                            }
                            v.push(LNode::kern(Scaled::pt(1)));
                            v.push(center(b, w).into_hlist());
                            let mut vb = vbox_nat(v);
                            let total = vb.height + vb.depth;
                            let axis = Scaled(size).xn_over_d(25, 100);
                            vb.height = total.div_int(2) + axis;
                            vb.depth = total - vb.height;
                            out.push(Atom {
                                class: AtomClass::Inner,
                                nodes: vec![
                                    LNode::kern(Scaled(size).div_int(18)),
                                    vb.into_vlist(),
                                    LNode::kern(Scaled(size).div_int(18)),
                                ],
                            });
                        }
                        "sqrt" => {
                            let inner = self.math_list(&last_arg(), size, font);
                            let b = hbox_nat(inner);
                            let mut nodes = Vec::new();
                            if let Some(r) = self.mglyph(Mf::Sy, 112, size) {
                                nodes.push(r);
                            }
                            let w = b.width;
                            let over = vbox_nat(vec![
                                LNode::Rule(Rule {
                                    width: Some(w),
                                    height: Some(Scaled::from_decimal(0, "4")),
                                    depth: Some(Scaled::ZERO),
                                }),
                                LNode::kern(Scaled::pt(1)),
                                b.into_hlist(),
                            ]);
                            nodes.push(over.into_vlist());
                            out.push(Atom {
                                class: AtomClass::Ord,
                                nodes,
                            });
                        }
                        "text" | "mbox" | "textrm" | "textnormal" | "textit" | "textbf"
                        | "mathrm" | "operatorname" | "mathit" | "textup" | "texttt" | "textsf"
                        | "mathsf" | "mathtt" | "hbox" => {
                            let ids = last_arg();
                            let s = ast
                                .plain_text(&ids)
                                .unwrap_or_else(|| folio_syntax::print_nodes(ast, &ids));
                            let italic = matches!(name.as_str(), "textit" | "mathit");
                            let b = self.math_text(&s, size, italic);
                            let class = if name == "operatorname" {
                                AtomClass::Op
                            } else {
                                AtomClass::Ord
                            };
                            out.push(Atom {
                                class,
                                nodes: vec![b.into_hlist()],
                            });
                        }
                        "mathbb" | "mathbf" | "boldsymbol" | "bm" | "mathcal" | "mathfrak"
                        | "mathscr" => {
                            let ids = last_arg();
                            let s = ast.plain_text(&ids).unwrap_or_default();
                            let mut nodes = Vec::new();
                            for ch in s.chars() {
                                let n = match name.as_str() {
                                    "mathbb" => self.mglyph(Mf::Bb, ch as u16, size),
                                    "mathcal" | "mathscr" => self.mglyph(Mf::Sy, ch as u16, size),
                                    "mathfrak" => {
                                        let id = self.raw_font("eufm10", size);
                                        id.and_then(|id| {
                                            let m = self.fonts.get(id).char(ch as u16)?;
                                            Some(LNode::Glyph(Glyph {
                                                font: id,
                                                ch: ch as u16,
                                                width: m.width,
                                                height: m.height,
                                                depth: m.depth,
                                            }))
                                        })
                                    }
                                    _ => self.mglyph(Mf::Bf, ch as u16, size),
                                };
                                if let Some(n) = n {
                                    nodes.push(n);
                                }
                            }
                            if nodes.is_empty() {
                                nodes = self.math_list(&ids, size, Mf::Bf);
                            }
                            out.push(Atom {
                                class: AtomClass::Ord,
                                nodes,
                            });
                        }
                        "," | ":" | ";" | "!" | "quad" | "qquad" | " " | "enspace" => {
                            let mu = Scaled(size).div_int(18);
                            let w = match name.as_str() {
                                "," => mu.mul_int(3),
                                ":" => mu.mul_int(4),
                                ";" => mu.mul_int(5),
                                "!" => -mu.mul_int(3),
                                "quad" => Scaled(size),
                                "qquad" => Scaled(size).mul_int(2),
                                _ => Scaled(size).div_int(3),
                            };
                            if let Some(last) = out.last_mut() {
                                last.nodes.push(LNode::kern(w));
                            } else {
                                out.push(Atom {
                                    class: AtomClass::Ord,
                                    nodes: vec![LNode::kern(w)],
                                });
                            }
                        }
                        "label" | "notag" | "nonumber" | "tag" | "limits" | "nolimits"
                        | "displaystyle" | "textstyle" | "scriptstyle" | "qedhere" | "\\"
                        | "intertext" => {}
                        "left" | "right" | "big" | "Big" | "bigl" | "bigr" | "Bigl" | "Bigr"
                        | "bigg" | "Bigg" => {
                            let a = self.atoms(&last_arg(), size, font);
                            out.extend(a);
                        }
                        _ => {
                            // accents and unknown commands: typeset the last argument
                            let ids = last_arg();
                            let mut a = self.atoms(&ids, size, font);
                            out.append(&mut a);
                        }
                    }
                }
                NodeKind::Environment(e) => {
                    // matrices, cases: rows separated, cells side by side
                    let mut rows_v = Vec::new();
                    for &b in &e.body {
                        if let NodeKind::Rows(rs) = ast.kind(b) {
                            for &r in rs {
                                if let NodeKind::Row(row) = ast.kind(r) {
                                    let mut line = Vec::new();
                                    for &cell in &row.cells {
                                        if let NodeKind::Cell(cc) = ast.kind(cell) {
                                            if !line.is_empty() {
                                                line.push(LNode::glue(Glue::fixed(Scaled(size))));
                                            }
                                            line.extend(self.math_list(cc, size, font));
                                        }
                                    }
                                    rows_v.push(hbox_nat(line).into_hlist());
                                }
                            }
                        }
                    }
                    let mut vb = vbox_nat(rows_v);
                    let total = vb.height + vb.depth;
                    vb.height = total.div_int(2) + Scaled(size).div_int(4);
                    vb.depth = total - vb.height;
                    out.push(Atom {
                        class: AtomClass::Inner,
                        nodes: vec![vb.into_vlist()],
                    });
                }
                NodeKind::Math(m) => {
                    let _ = m.delim == MathDelim::Dollar;
                    let l = self.math_list(&m.body, size, font);
                    out.push(Atom {
                        class: AtomClass::Ord,
                        nodes: l,
                    });
                }
                NodeKind::Rows(rs) => {
                    for &r in rs {
                        let mut a = self.atoms(&[r], size, font);
                        out.append(&mut a);
                    }
                }
                NodeKind::Row(r) => {
                    let cells = r.cells.clone();
                    let mut a = self.atoms(&cells, size, font);
                    out.append(&mut a);
                }
                NodeKind::Cell(c) => {
                    let c = c.clone();
                    let mut a = self.atoms(&c, size, font);
                    out.append(&mut a);
                }
                _ => {}
            }
        }
        out
    }

    fn math_text(&mut self, s: &str, size: i32, italic: bool) -> BoxNode {
        self.push_state();
        self.st_mut().size_sp = Some(size);
        if italic {
            self.st_mut().shape = crate::tree::Shape::Italic;
        } else {
            self.st_mut().shape = crate::tree::Shape::Upright;
        }
        self.st_mut().family = crate::tree::Family::Roman;
        let b = self.hbox_of(&[crate::tree::Node::Text(s.to_string())]);
        self.pop_state();
        b
    }

    /// Inline math in a paragraph (placeholder layout).
    pub(crate) fn placeholder_inline_math(&mut self, body: &[NodeId], _display: bool) {
        let size = self.size_sp();
        let list = self.math_list(body, size, Mf::Mi);
        self.push_node(LNode::Math(folio_layout::MathNode {
            width: Scaled::ZERO,
            after: false,
        }));
        for n in list {
            self.push_node(n);
        }
        self.push_node(LNode::Math(folio_layout::MathNode {
            width: Scaled::ZERO,
            after: true,
        }));
        self.push_item(crate::typeset::HItem::Sf(1000));
    }

    /// Display math rows: (row box, equation number) (placeholder layout).
    pub(crate) fn placeholder_display_rows(
        &mut self,
        m: &crate::tree::MathEnv,
    ) -> Vec<(BoxNode, Option<String>)> {
        let ast = self.ast;
        let size = self.size_sp();
        let rows: Vec<Vec<NodeId>> = match m.body.first().map(|&b| ast.kind(b)) {
            Some(NodeKind::Rows(rs)) => rs
                .iter()
                .map(|&r| match ast.kind(r) {
                    NodeKind::Row(row) => row.cells.clone(),
                    _ => vec![r],
                })
                .collect(),
            _ => vec![m.body.clone()],
        };
        let mut out = Vec::new();
        let n_numbers = m.numbers.len();
        for (i, r) in rows.iter().enumerate() {
            let list = self.math_list(r, size, Mf::Mi);
            if list.is_empty() && i + 1 == rows.len() && i > 0 {
                continue;
            }
            let num = if n_numbers == rows.len() {
                m.numbers.get(i).cloned().flatten()
            } else if i + 1 == rows.len() {
                m.numbers.first().cloned().flatten()
            } else {
                None
            };
            out.push((hbox_nat(list), num));
        }
        out
    }
}

// ------------------------------------------------------------------ folio-math

/// The math font package setup (`folio_math::setup`) the document's class and
/// packages select (SPEC §6.5): acmart's (and aamas.cls's) libertine +
/// newtxmath, newtxmath with newtxtext, alone or with its `libertine`
/// option, mathptmx, mathpazo, newpxmath with newpxtext or alone, txfonts,
/// pxfonts, libertinust1math, kpfonts; `None` is Computer Modern.
pub(crate) fn math_setup(doc: &crate::tree::Document) -> Option<&'static folio_math::setup::Setup> {
    let p = &doc.settings.packages;
    let has = |n: &str| p.contains_key(n);
    let name = if matches!(doc.class.name.as_str(), "acmart" | "aamas") {
        "acmart"
    } else if let Some(o) = p.get("newtxmath") {
        if o.iter().any(|o| o.trim() == "libertine") {
            "newtx-libertine"
        } else if has("newtxtext") {
            "newtx"
        } else {
            "newtxmath"
        }
    } else if has("newpxmath") {
        if has("newpxtext") {
            "newpx"
        } else {
            "newpxmath"
        }
    } else if let Some(n) = [
        "mathptmx",
        "mathpazo",
        "txfonts",
        "pxfonts",
        "libertinust1math",
        "kpfonts",
    ]
    .into_iter()
    .find(|n| has(n))
    {
        n
    } else {
        return None;
    };
    folio_math::setup::by_name(name)
}

const TEXT_COMMANDS: &[&str] = &[
    "text",
    "textnormal",
    "textrm",
    "textbf",
    "textit",
    "textsf",
    "texttt",
    "textup",
    "textsl",
    "textmd",
    "textsc",
    "emph",
    "mbox",
    "hbox",
    "makebox",
    "intertext",
    "shortintertext",
    "tag",
    "raisebox",
    "rule",
    "vcenter",
    "xymatrix",
];

impl Engine<'_> {
    /// The math font set for the current text size (loaded once per size).
    #[allow(clippy::map_entry)] // an entry would borrow `self` across the warning
    fn math_fonts_ready(&mut self) -> Option<i32> {
        let size = self.size_sp();
        // math sizes follow the normal size of the class for the body text
        if !self.math.fonts.contains_key(&size) {
            let s = &self.doc.settings.packages;
            let ams = s.contains_key("amsmath") || s.contains_key("mathtools");
            let amssymb = s.contains_key("amssymb") || s.contains_key("amsfonts");
            let cfg = folio_math::MathConfig {
                text_size: Scaled(size),
                amsmath: ams,
                amssymb,
                setup: math_setup(self.doc),
            };
            let mut mf = folio_math::MathFonts::load(self.resolver, &mut self.fonts, cfg);
            if let (Err(e), true) = (&mf, cfg.setup.is_some()) {
                // a package setup whose fonts are missing falls back to Computer Modern
                let msg =
                    format!("math font package fonts missing ({e}); math set in Computer Modern");
                self.warn_once("math:setup-fonts", msg);
                let cm = folio_math::MathConfig { setup: None, ..cfg };
                mf = folio_math::MathFonts::load(self.resolver, &mut self.fonts, cm);
            }
            self.math.fonts.insert(size, mf.ok());
        }
        self.math
            .fonts
            .get(&size)
            .and_then(Option::as_ref)
            .map(|_| size)
    }

    /// Pre-typesets the text-mode material of a formula (`\text{..}` etc.) at the three
    /// math sizes, for folio-math's text callback.
    fn math_texts(
        &mut self,
        body: &[NodeId],
        sizes: [Scaled; 3],
    ) -> std::collections::HashMap<(Vec<NodeId>, i32), BoxNode> {
        let ast = self.ast;
        let mut reqs: Vec<Vec<NodeId>> = Vec::new();
        for &b in body {
            ast.walk(b, |n| {
                if let NodeKind::Command(c) = ast.kind(n) {
                    if TEXT_COMMANDS.contains(&ast.str(c.name)) {
                        reqs.push(vec![n]);
                        if let Some(a) = c.args.iter().rev().find_map(|a| a.nodes()) {
                            reqs.push(a.to_vec());
                        }
                    }
                }
            });
        }
        let mut map = std::collections::HashMap::new();
        for r in reqs {
            let nodes = crate::build::fragment(ast, &r);
            // an `\xymatrix` is an \hbox: folio-math asks for it at the text size only
            let xy = matches!(r.as_slice(), [n] if ast.command_name(*n) == Some("xymatrix"));
            for s in sizes.into_iter().take(if xy { 1 } else { 3 }) {
                if map.contains_key(&(r.clone(), s.0)) {
                    continue;
                }
                self.push_state();
                self.st_mut().size_sp = Some(s.0);
                let mut b = self.hbox_of(&nodes);
                if xy {
                    // xy-pic in math mode: the matrix's reference point on the axis
                    b = self.xy_on_axis(b);
                }
                self.pop_state();
                map.insert((r.clone(), s.0), b);
            }
        }
        map
    }

    fn math_warnings(&mut self, w: Vec<folio_math::MathWarning>) {
        for x in w {
            let msg = match &x {
                folio_math::MathWarning::MissingChar { font, ch } => {
                    format!("missing character {ch} in math font `{font}`")
                }
                folio_math::MathWarning::UnknownCommand(c) => format!("unknown math command `{c}`"),
                other => format!("math: {other:?}"),
            };
            let key = format!("math:{msg}");
            self.warn_once(&key, msg);
        }
    }

    /// Inline math in a paragraph (SPEC §6.5 via folio-math).
    /// The math parameters in the current state: the class's, with the current
    /// `\baselineskip` (and so `\strutbox`), display skips, `\jot` and `\arraycolsep`
    /// (SPEC §5.6).
    fn math_params(&mut self) -> folio_math::MathParams {
        let mut p =
            folio_math::MathParams::latex(self.doc.class.size).with_setup(math_setup(self.doc));
        let bs = self.baselineskip();
        p.baseline_skip = bs;
        let seven = folio_layout::scaled::round_decimals("7");
        let three = folio_layout::scaled::round_decimals("3");
        p.strut_height = bs.width.xn_over_d(seven, 65536);
        p.strut_depth = bs.width.xn_over_d(three, 65536);
        for (name, slot) in [
            ("abovedisplayskip", &mut p.above_display_skip),
            ("belowdisplayskip", &mut p.below_display_skip),
            ("abovedisplayshortskip", &mut p.above_display_short_skip),
            ("belowdisplayshortskip", &mut p.below_display_short_skip),
        ] {
            if let Some(g) = self.st().lengths.get(name) {
                *slot = *g;
            }
        }
        if let Some(g) = self.st().lengths.get("jot") {
            p.jot = g.width;
        }
        if let Some(g) = self.register("lineskip") {
            p.line_skip = g;
        }
        if let Some(g) = self.register("lineskiplimit") {
            p.line_skip_limit = g.width;
        }
        if let Some(g) = self.st().lengths.get("arraycolsep") {
            p.array_col_sep = g.width;
        }
        p
    }

    pub(crate) fn inline_math(&mut self, body: &[NodeId], display: bool) {
        let Some(size) = self.math_fonts_ready() else {
            self.placeholder_inline_math(body, display);
            return;
        };
        let sizes = self.math.fonts[&size]
            .as_ref()
            .map(|m| m.sizes)
            .unwrap_or_default();
        let texts = self.math_texts(body, sizes);
        let params = self.math_params();
        let f = {
            let mf = self.math.fonts[&size].as_ref().expect("checked");
            let mut cb =
                |req: &folio_math::TextRequest<'_>, _: &folio_layout::FontStore| -> BoxNode {
                    texts
                        .get(&(req.nodes.to_vec(), req.size.0))
                        .cloned()
                        .unwrap_or_default()
                };
            let mut ml =
                folio_math::MathLayout::new(self.ast, mf, &self.fonts, &params).with_text(&mut cb);
            if display {
                let f = ml.formula(body, folio_math::Style::Display, false);
                let b = f.clone().into_hbox();
                folio_math::Formula {
                    list: vec![b.into_hlist()],
                    ..f
                }
            } else {
                ml.inline(body)
            }
        };
        self.math_warnings(f.warnings);
        for n in f.list {
            self.push_node(n);
        }
        self.push_item(crate::typeset::HItem::Sf(1000));
    }

    /// A formula typeset in `style` as an hbox (xy-pic entries and labels, SPEC §5.8),
    /// with the math axis of the text size (`\fontdimen22\textfont2`). `None` without
    /// math fonts.
    pub(crate) fn math_box(
        &mut self,
        body: &[NodeId],
        style: folio_math::Style,
    ) -> Option<(BoxNode, Scaled)> {
        let size = self.math_fonts_ready()?;
        let sizes = self.math.fonts[&size]
            .as_ref()
            .map(|m| m.sizes)
            .unwrap_or_default();
        let texts = self.math_texts(body, sizes);
        let params = self.math_params();
        let (f, axis) = {
            let mf = self.math.fonts[&size].as_ref().expect("checked");
            let axis = mf
                .font(folio_math::Fam::SY, folio_math::Size::Text)
                .map_or(Scaled::ZERO, |id| self.fonts.get(id).param(22));
            let mut cb =
                |req: &folio_math::TextRequest<'_>, _: &folio_layout::FontStore| -> BoxNode {
                    texts
                        .get(&(req.nodes.to_vec(), req.size.0))
                        .cloned()
                        .unwrap_or_default()
                };
            let mut ml =
                folio_math::MathLayout::new(self.ast, mf, &self.fonts, &params).with_text(&mut cb);
            (ml.formula(body, style, false), axis)
        };
        self.math_warnings(f.warnings.clone());
        Some((f.into_hbox(), axis))
    }

    /// Display math (`equation`, `\[..\]`, `align`, ...) via folio-math; returns
    /// `false` if the math fonts are unavailable.
    pub(crate) fn display_math_fm(
        &mut self,
        m: &crate::tree::MathEnv,
        pre_display_size: Scaled,
    ) -> bool {
        let Some(size) = self.math_fonts_ready() else {
            return false;
        };
        let sizes = self.math.fonts[&size]
            .as_ref()
            .map(|m| m.sizes)
            .unwrap_or_default();
        let texts = self.math_texts(&m.body, sizes);
        let params = self.math_params();
        let numbers: Vec<Option<BoxNode>> = m
            .numbers
            .iter()
            .map(|n| {
                n.as_ref().map(|n| {
                    self.push_state();
                    self.font_decl(crate::tree::FontDecl::Normal);
                    let b = self.hbox_of(&[crate::tree::Node::Text(format!("({n})"))]);
                    self.pop_state();
                    b
                })
            })
            .collect();
        let dp = folio_math::DisplayParams {
            display_width: self.line_width(),
            display_indent: self.left_margin(),
            pre_display_size,
            tag_side: if self.doc.leqno() {
                folio_math::TagSide::Left
            } else {
                folio_math::TagSide::Right
            },
        };
        let base = m.name.trim_end_matches('*');
        let kind = folio_math::AlignKind::from_env(base);
        let mut vlb = folio_layout::VListBuilder::new();
        vlb.prev_depth = self.ctx_prev_depth();
        let warnings = {
            let mf = self.math.fonts[&size].as_ref().expect("checked");
            let mut cb =
                |req: &folio_math::TextRequest<'_>, _: &folio_layout::FontStore| -> BoxNode {
                    texts
                        .get(&(req.nodes.to_vec(), req.size.0))
                        .cloned()
                        .unwrap_or_default()
                };
            let mut ml =
                folio_math::MathLayout::new(self.ast, mf, &self.fonts, &params).with_text(&mut cb);
            if let Some(k) = kind {
                let rows = ml.align_rows(&m.body);
                let mut nums: Vec<Option<BoxNode>> = Vec::with_capacity(rows.len());
                if k == folio_math::AlignKind::Multline {
                    for i in 0..rows.len() {
                        nums.push(if i + 1 == rows.len() {
                            numbers.first().cloned().flatten()
                        } else {
                            None
                        });
                    }
                } else {
                    for i in 0..rows.len() {
                        nums.push(numbers.get(i).cloned().flatten());
                    }
                }
                let mut inter = |_: &[NodeId], _: &mut folio_layout::VListBuilder| {};
                ml.align(k, &rows, &nums, &dp, &mut vlb, &mut inter)
                    .warnings
            } else {
                let num = numbers.first().cloned().flatten();
                ml.display(&m.body, num, &dp, &mut vlb).1
            }
        };
        self.math_warnings(warnings);
        let pd = vlb.prev_depth;
        for n in vlb.finish() {
            self.vpush(n);
        }
        self.set_ctx_prev_depth(pd);
        true
    }
}

#[cfg(test)]
mod setup_tests {
    use crate::testing::compile;

    fn setup_of(src: &str) -> Option<&'static str> {
        super::math_setup(&compile(src).doc).map(|s| s.name)
    }

    /// SPEC §6.5: the math font setup follows the class and the math font packages.
    #[test]
    fn s6_5_math_setup_follows_packages() {
        let doc =
            |p: &str| format!("\\documentclass{{article}}{p}\\begin{{document}}x\\end{{document}}");
        assert_eq!(setup_of(&doc("\\usepackage{amsmath}")), None);
        assert_eq!(
            setup_of(&doc("\\usepackage{newtxtext,newtxmath}")),
            Some("newtx")
        );
        assert_eq!(setup_of(&doc("\\usepackage{newtxmath}")), Some("newtxmath"));
        assert_eq!(
            setup_of(&doc(
                "\\usepackage{libertine}\\usepackage[libertine]{newtxmath}"
            )),
            Some("newtx-libertine")
        );
        assert_eq!(setup_of(&doc("\\usepackage{mathptmx}")), Some("mathptmx"));
        assert_eq!(
            setup_of(&doc("\\usepackage{newpxtext,newpxmath}")),
            Some("newpx")
        );
        assert_eq!(setup_of(&doc("\\usepackage{kpfonts}")), Some("kpfonts"));
        assert_eq!(
            setup_of("\\documentclass[sigconf]{acmart}\\begin{document}x\\end{document}"),
            Some("acmart")
        );
    }
}
