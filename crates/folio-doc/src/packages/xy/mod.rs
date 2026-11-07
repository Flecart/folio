//! xy-pic (SPEC §5.8, D-301): a native subset of `\xymatrix`. The builder side lives
//! here: the matrix is read from the AST into a [`Matrix`] (`Node::XyMatrix`), whose
//! entries stay formulas (their AST nodes) and whose arrows are read from the tokens
//! of each entry after the first `\ar`. The layout is `typeset.rs` (mounted by the
//! typesetter): entry boxes, xy-pic's spacing, arrows as `Whatsit::Stroke` paths
//! (ADR-0015), labels, and the box as xy-pic sizes it.
//!
//! Supported: the setup `@C=`, `@R=`, `@=`, `@+`, `@-`, `@!`, `@M=` before the body
//! (`@atspec`), entries with `*[l]`/`**[r]` shapes, `\ar` with a target `[udlr..]`,
//! labels `^`, `_`, `|` with the positions `-`, `<`, `>`, `(f)`, the styles `@{..}`
//! (tails, stems `-`, `=`, `.`, `--`, heads `>`, `>>`, `<`, `|`, hooks), shifts `@<d>`,
//! curves `@/^d/`, and the 2-cells `\rtwocell` and friends. `\xy..\endxy`, `\POS`,
//! `\save`/`\restore` and named targets are accepted and draw nothing (W0301).

use super::api::prelude::*;
use folio_syntax::ast::NodeKind;
use folio_syntax::NodeId;

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["xy"],
    commands: &[
        (&["xymatrix"], xymatrix),
        (
            &[
                "ar",
                "SelectTips",
                "UseAllTwocells",
                "UseTwocells",
                "UseHalfTwocells",
                "CompileMatrices",
                "NoCompileMatrices",
                "SilentMatrices",
                "NoisyMatrices",
                "uppercurveobject",
                "lowercurveobject",
                "twocellhead",
                "twocelltail",
                "entrymodifiers",
                "xyoption",
                "POS",
                "save",
                "restore",
                "xy",
                "endxy",
            ],
            ignore,
        ),
        (TWOCELLS, ignore),
    ],
    signatures: SIGNATURES,
    ..Module::EMPTY
};

/// The 2-cell commands: `\<dir>twocell`.
const TWOCELLS: &[&str] = &[
    "rtwocell",
    "ltwocell",
    "utwocell",
    "dtwocell",
    "drtwocell",
    "dltwocell",
    "urtwocell",
    "ultwocell",
    "rrtwocell",
    "lltwocell",
    "ddtwocell",
    "uutwocell",
];

/// `signatures/xy.sig`, generated from here
/// (`FOLIO_REGEN_SIGS=1 cargo test -p folio-doc --lib s5_8_module_signatures`).
const SIGNATURES: &str = r"# xy-pic (SPEC §5.8): \xymatrix@C=1pc{..} reads its setup (@atspec) and an
# alignment body in math; \ar and the 2-cells read their arrows from the tokens after them.
\xymatrix  m @marg=1 @alignarg=1 @atspec
\ar \POS \save \restore \xy \endxy -
\rtwocell \ltwocell \utwocell \dtwocell \drtwocell \dltwocell \urtwocell \ultwocell -
\rrtwocell \lltwocell \ddtwocell \uutwocell -
\SelectTips  m m
\UseAllTwocells \UseTwocells \UseHalfTwocells \CompileMatrices \NoCompileMatrices -
\SilentMatrices \NoisyMatrices -
\uppercurveobject \lowercurveobject \twocellhead \twocelltail \entrymodifiers  m
\xyoption  m
";

/// An `\xymatrix`: the setup and the entries by row.
#[derive(Clone, Debug, PartialEq)]
pub struct Matrix {
    /// The setup before the body (`@C=3pc@R=1pc`), as written.
    pub spec: String,
    /// The entries, row by row.
    pub rows: Vec<Vec<Cell>>,
    /// The 2-cells' curves are drawn (no blank `\uppercurveobject{{ }}` before).
    pub curves: bool,
}

/// How an entry sits on its reference point (xy-pic's `shape [l]`/`[r]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CellShape {
    /// Centred.
    #[default]
    Center,
    /// `[l]`: the entry extends to the left of its reference point.
    Left,
    /// `[r]`: the entry extends to the right.
    Right,
}

/// One entry: a formula and the arrows that start at it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Cell {
    /// The formula (AST nodes).
    pub body: Vec<NodeId>,
    /// Its shape.
    pub shape: CellShape,
    /// `*{..}` instead of `**{..}`: no object margin.
    pub bare: bool,
    /// The arrows.
    pub arrows: Vec<Arrow>,
}

/// Where a label is put across the arrow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// `^`: left of the direction.
    Above,
    /// `_`: right of the direction.
    Below,
    /// `|`: on the arrow, which is broken around it.
    Break,
}

/// Where a label is put along the arrow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pos {
    /// A fraction of the way between the entries' centres (default `(.5)`).
    Frac(f64),
    /// `-`: the middle of the drawn arrow.
    Mid,
    /// `<`, `<<`, ..: the start of the drawn arrow, moved on 3pt per extra `<`.
    Start(u32),
    /// `>`, `>>`, ..: its end, moved back 3pt per extra `>`.
    End(u32),
}

/// A label of an arrow.
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    /// Across.
    pub side: Side,
    /// Along.
    pub pos: Pos,
    /// The formula (AST nodes), set in `\scriptstyle`.
    pub body: Vec<NodeId>,
}

/// An arrow (`\ar`) or a 2-cell.
#[derive(Clone, Debug, PartialEq)]
pub struct Arrow {
    /// The target, in rows and columns from the entry.
    pub to: (i32, i32),
    /// The tail tip (`<`, `>`, `|`, `^(`, `_(`, ..), empty for none.
    pub tail: String,
    /// The stem: `-`, `=`, `.`, `--`, `:`, `~`; empty draws no line.
    pub stem: String,
    /// The head tip (`>`, `>>`, `<`, `|`, ..), empty for none.
    pub head: String,
    /// `@<d>`: the arrow slid by `d` to its left.
    pub shift: Option<String>,
    /// `@/^d/`, `@/_d/`: curved by `d` (empty: .5pc) to the left (`true`) or right.
    pub curve: Option<(bool, String)>,
    /// The labels.
    pub labels: Vec<Label>,
    /// A 2-cell: its curvature (`<n>`) and its middle label.
    pub twocell: Option<TwoCell>,
}

/// A 2-cell (`\rtwocell<n>^f_g{\alpha}`).
#[derive(Clone, Debug, PartialEq)]
pub struct TwoCell {
    /// `<n>`: the curvature.
    pub curvature: Option<f64>,
    /// The label of the 2-cell arrow, if any.
    pub label: Option<(Side, Vec<NodeId>)>,
}

impl Arrow {
    fn new() -> Arrow {
        Arrow {
            to: (0, 0),
            tail: String::new(),
            stem: "-".into(),
            head: ">".into(),
            shift: None,
            curve: None,
            labels: Vec::new(),
            twocell: None,
        }
    }
}

/// A token of an entry after its formula.
#[derive(Clone, Debug)]
enum Tok {
    /// A character.
    Ch(char, NodeId),
    /// A command.
    Cs(NodeId),
    /// A `{..}` group.
    Grp(NodeId),
    /// A braced script operand of several nodes.
    Script(Vec<NodeId>),
    /// A space.
    Sp,
}

/// `\xymatrix@spec{rows}`.
fn xymatrix(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let mut spec = String::new();
    let mut body = None;
    for a in &call.cmd.args {
        match (&a.shape, &a.value) {
            (ArgShape::Bracket, ArgValue::Verbatim(s)) => spec = b.s(*s).to_string(),
            (ArgShape::Brace, ArgValue::Nodes(n)) => body = Some(n.clone()),
            _ => {}
        }
    }
    let Some(body) = body else {
        return true;
    };
    let ast = b.ast;
    let mut rows = Vec::new();
    let mut twocells = false;
    for &n in &body {
        let NodeKind::Rows(rs) = ast.kind(n) else {
            continue;
        };
        for &r in rs {
            let NodeKind::Row(row) = ast.kind(r) else {
                continue;
            };
            let mut cells = Vec::new();
            for &c in &row.cells {
                let NodeKind::Cell(ids) = ast.kind(c) else {
                    continue;
                };
                let cell = read_cell(b, ids);
                twocells |= cell.arrows.iter().any(|a| a.twocell.is_some());
                cells.push(cell);
            }
            rows.push(cells);
        }
    }
    // a last row of one empty entry is the `\\` before the closing brace
    if rows.len() > 1
        && rows
            .last()
            .is_some_and(|r| r.iter().all(|c| c.body.is_empty() && c.arrows.is_empty()))
    {
        rows.pop();
    }
    let curves = !(twocells && blank_curves_before(b, call.span));
    out.push(Node::XyMatrix(Box::new(Matrix { spec, rows, curves })));
    true
}

/// A blank `\uppercurveobject{{ }}` in the same formula, before the matrix.
fn blank_curves_before(b: &Builder<'_>, at: Span) -> bool {
    find_commands(b, &["uppercurveobject"])
        .iter()
        .any(|&(id, _)| {
            let s = b.ast.span(id);
            s.file == at.file && s.end <= at.start && at.start - s.end < 200
        })
}

/// Whether `id` is an xy-pic command that starts the decorations of an entry.
fn is_xy_command(b: &Builder<'_>, id: NodeId) -> bool {
    b.ast
        .command_name(id)
        .is_some_and(|n| n == "ar" || TWOCELLS.contains(&n) || matches!(n, "save" | "POS"))
}

/// The first node of an entry that is (or has as script base) an xy-pic command.
fn starts_decorations(b: &Builder<'_>, id: NodeId) -> bool {
    match b.ast.kind(id) {
        NodeKind::Scripts(s) => s.base.is_some_and(|x| is_xy_command(b, x)),
        _ => is_xy_command(b, id),
    }
}

/// Reads one entry: its formula, shape and arrows.
fn read_cell(b: &mut Builder<'_>, ids: &[NodeId]) -> Cell {
    let split = ids
        .iter()
        .position(|&i| starts_decorations(b, i))
        .unwrap_or(ids.len());
    let mut cell = Cell::default();
    let mut body: Vec<NodeId> = ids[..split].to_vec();
    entry_modifiers(b, &mut body, &mut cell);
    cell.body = body;
    let mut toks = Vec::new();
    flatten(b, &ids[split..], &mut toks);
    let mut i = 0;
    while let Some(t) = toks.get(i) {
        match *t {
            Tok::Cs(id) if is_xy_command(b, id) => {
                let name = b.ast.command_name(id).unwrap_or("").to_string();
                i += 1;
                if name == "ar" {
                    let a = read_arrow(b, &toks, &mut i, None);
                    cell.arrows.push(a);
                } else if let Some(dirs) = name.strip_suffix("twocell") {
                    let to = target(dirs);
                    let a = read_arrow(b, &toks, &mut i, Some(to));
                    cell.arrows.push(a);
                } else {
                    // \save .. \restore, \POS: positions only (W0301)
                    warn_unsupported(
                        b,
                        "xy:pos",
                        b.ast.span(id),
                        "xy-pic `\\save`/`\\POS` positions draw nothing",
                    );
                    while i < toks.len() && !matches!(toks[i], Tok::Cs(x) if is_xy_command(b, x)) {
                        i += 1;
                    }
                }
            }
            _ => i += 1,
        }
    }
    cell
}

/// `*[l]{..}`, `**[l]{..}`: the entry's shape and formula.
fn entry_modifiers(b: &Builder<'_>, body: &mut Vec<NodeId>, cell: &mut Cell) {
    let mut toks = Vec::new();
    flatten(b, body, &mut toks);
    let first = toks.iter().position(|t| !matches!(t, Tok::Sp));
    let Some(f) = first else {
        body.clear();
        return;
    };
    if !matches!(toks[f], Tok::Ch('*', _)) {
        return;
    }
    let mut i = f + 1;
    let double = matches!(toks.get(i), Some(Tok::Ch('*', _)));
    if double {
        i += 1;
    }
    let mut shape = String::new();
    if matches!(toks.get(i), Some(Tok::Ch('[', _))) {
        i += 1;
        while let Some(Tok::Ch(c, _)) = toks.get(i) {
            i += 1;
            if *c == ']' {
                break;
            }
            shape.push(*c);
        }
    }
    while matches!(toks.get(i), Some(Tok::Sp)) {
        i += 1;
    }
    if let Some(Tok::Grp(g)) = toks.get(i) {
        if let NodeKind::Group(ch) = b.ast.kind(*g) {
            *body = ch.clone();
        }
        cell.shape = match shape.as_str() {
            "l" => CellShape::Left,
            "r" => CellShape::Right,
            _ => CellShape::Center,
        };
        cell.bare = !double;
    }
}

/// Flattens AST nodes into tokens: script operands follow their `^`/`_`.
fn flatten(b: &Builder<'_>, ids: &[NodeId], out: &mut Vec<Tok>) {
    let ast = b.ast;
    for &id in ids {
        match ast.kind(id) {
            NodeKind::Space | NodeKind::ParBreak | NodeKind::Comment(_) => out.push(Tok::Sp),
            NodeKind::Text(s) => {
                for c in ast.str(*s).chars() {
                    out.push(if c.is_whitespace() {
                        Tok::Sp
                    } else {
                        Tok::Ch(c, id)
                    });
                }
            }
            NodeKind::MathChar { ch, .. } => out.push(Tok::Ch(*ch, id)),
            NodeKind::Group(_) => out.push(Tok::Grp(id)),
            NodeKind::Scripts(s) => {
                if let Some(base) = s.base {
                    flatten(b, &[base], out);
                }
                for _ in 0..s.primes {
                    out.push(Tok::Ch('\'', id));
                }
                let start = |v: &Vec<NodeId>| v.first().map_or(u32::MAX, |&n| ast.span(n).start);
                let mut ops: Vec<(char, &Vec<NodeId>)> = Vec::new();
                if let Some(v) = &s.sup {
                    ops.push(('^', v));
                }
                if let Some(v) = &s.sub {
                    ops.push(('_', v));
                }
                ops.sort_by_key(|(_, v)| start(v));
                for (c, v) in ops {
                    out.push(Tok::Ch(c, id));
                    match v.as_slice() {
                        // `^-`, `^>`, `^f`: one character, read as a token
                        [n] if matches!(
                            ast.kind(*n),
                            NodeKind::MathChar { .. } | NodeKind::Text(_) | NodeKind::Group(_)
                        ) =>
                        {
                            flatten(b, v, out);
                        }
                        _ => out.push(Tok::Script(v.clone())),
                    }
                }
            }
            _ => out.push(Tok::Cs(id)),
        }
    }
}

/// A direction string (`dr`, `rr`, `u`) as rows and columns.
fn target(dirs: &str) -> (i32, i32) {
    let mut t = (0, 0);
    for c in dirs.chars() {
        match c {
            'u' => t.0 -= 1,
            'd' => t.0 += 1,
            'l' => t.1 -= 1,
            'r' => t.1 += 1,
            _ => {}
        }
    }
    t
}

/// The characters up to `close` (not included), consumed with it.
fn chars_until(toks: &[Tok], i: &mut usize, close: char) -> String {
    let mut s = String::new();
    while let Some(t) = toks.get(*i) {
        match *t {
            Tok::Ch(c, _) if c == close => {
                *i += 1;
                break;
            }
            Tok::Ch(c, _) => s.push(c),
            _ => {}
        }
        *i += 1;
    }
    s
}

/// The nodes of a label operand.
fn label_nodes(b: &Builder<'_>, t: &Tok) -> Vec<NodeId> {
    match t {
        Tok::Grp(g) => match b.ast.kind(*g) {
            NodeKind::Group(ch) => ch.clone(),
            _ => vec![*g],
        },
        Tok::Script(v) => v.clone(),
        Tok::Cs(id) | Tok::Ch(_, id) => vec![*id],
        Tok::Sp => Vec::new(),
    }
}

/// Reads an arrow's form, target and labels after `\ar` (or a 2-cell after
/// `\<dir>twocell`, whose target is given), up to the next xy-pic command.
fn read_arrow(b: &Builder<'_>, toks: &[Tok], i: &mut usize, cell2: Option<(i32, i32)>) -> Arrow {
    let mut a = Arrow::new();
    if let Some(to) = cell2 {
        a.to = to;
        a.twocell = Some(TwoCell {
            curvature: None,
            label: None,
        });
    }
    while *i < toks.len() {
        match &toks[*i] {
            Tok::Cs(id) if is_xy_command(b, *id) => break,
            Tok::Ch('@', _) => {
                *i += 1;
                read_form(b, toks, i, &mut a);
            }
            Tok::Ch('<', _) if a.twocell.is_some() => {
                *i += 1;
                let s = chars_until(toks, i, '>');
                if let Some(t) = a.twocell.as_mut() {
                    t.curvature = s.trim().parse().ok();
                }
            }
            Tok::Ch('[', _) => {
                *i += 1;
                let s = chars_until(toks, i, ']');
                if cell2.is_none() {
                    a.to = target(&s);
                }
            }
            Tok::Ch(c @ ('^' | '_' | '|'), _) => {
                let side = match c {
                    '^' => Side::Above,
                    '_' => Side::Below,
                    _ => Side::Break,
                };
                *i += 1;
                let (pos, body) = read_label(b, toks, i);
                a.labels.push(Label { side, pos, body });
            }
            Tok::Grp(g) if a.twocell.is_some() => {
                // the 2-cell's own label: `{^\alpha}`, `{\alpha}`
                let mut inner = Vec::new();
                if let NodeKind::Group(ch) = b.ast.kind(*g) {
                    flatten(b, ch, &mut inner);
                }
                let mut j = 0;
                while matches!(inner.get(j), Some(Tok::Sp)) {
                    j += 1;
                }
                let side = match inner.get(j) {
                    Some(Tok::Ch('^', _)) => {
                        j += 1;
                        Side::Above
                    }
                    Some(Tok::Ch('_', _)) => {
                        j += 1;
                        Side::Below
                    }
                    _ => Side::Break,
                };
                let body = if j == 0 {
                    label_nodes(b, &toks[*i])
                } else {
                    inner[j..]
                        .iter()
                        .filter(|t| !matches!(t, Tok::Sp))
                        .flat_map(|t| label_nodes(b, t))
                        .collect()
                };
                if let Some(t) = a.twocell.as_mut() {
                    t.label = Some((side, body));
                }
                *i += 1;
            }
            _ => *i += 1,
        }
    }
    a
}

/// `@{style}`, `@<shift>`, `@/^curve/`, `@=`, ...: one form after `@`.
fn read_form(b: &Builder<'_>, toks: &[Tok], i: &mut usize, a: &mut Arrow) {
    let Some(t) = toks.get(*i) else {
        return;
    };
    match t {
        Tok::Grp(g) => {
            let src = match b.ast.kind(*g) {
                NodeKind::Group(ch) => b.src(ch),
                _ => String::new(),
            };
            set_style(a, &src, false);
            *i += 1;
        }
        Tok::Ch(c, _) => {
            let c = *c;
            *i += 1;
            match c {
                '^' | '_' | '0' | '1' | '2' | '3' => {
                    if let Some(Tok::Grp(g)) = toks.get(*i) {
                        let src = match b.ast.kind(*g) {
                            NodeKind::Group(ch) => b.src(ch),
                            _ => String::new(),
                        };
                        set_style(a, &src, c == '2');
                        *i += 1;
                    }
                }
                '<' => a.shift = Some(chars_until(toks, i, '>').trim().to_string()),
                '/' => {
                    let s = chars_until(toks, i, '/');
                    let s = s.trim();
                    let (up, d) = match s.chars().next() {
                        Some('_') => (false, &s[1..]),
                        Some('^') => (true, &s[1..]),
                        _ => (true, s),
                    };
                    a.curve = Some((up, d.trim().to_string()));
                }
                '(' => {
                    let _ = chars_until(toks, i, ')');
                }
                '[' => {
                    let _ = chars_until(toks, i, ']');
                }
                '=' => a.stem = "=".into(),
                '-' => a.stem = "-".into(),
                '.' => a.stem = ".".into(),
                ':' => a.stem = ":".into(),
                '~' => a.stem = "~".into(),
                '!' => a.stem = "--".into(),
                '*' => {
                    if matches!(toks.get(*i), Some(Tok::Grp(_))) {
                        *i += 1;
                    }
                }
                _ => {}
            }
        }
        _ => *i += 1,
    }
}

/// An arrow style `tail stem head` (`->`, `=>`, `^{(}->`, `>->`, `->>`, `<-`, `..>`).
fn set_style(a: &mut Arrow, src: &str, double: bool) {
    let s: String = src.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes: Vec<char> = s.chars().collect();
    let mut i = 0;
    let tip = |i: &mut usize| -> String {
        let mut t = String::new();
        while *i < bytes.len() {
            let c = bytes[*i];
            if matches!(
                c,
                '<' | '>' | '(' | ')' | '|' | '+' | '/' | 'x' | 'o' | '`' | '\''
            ) {
                t.push(c);
                *i += 1;
            } else if matches!(c, '^' | '_') && bytes.get(*i + 1) == Some(&'{') {
                // a variant tip: ^{(} (upper hook)
                t.push(c);
                *i += 2;
                while *i < bytes.len() && bytes[*i] != '}' {
                    t.push(bytes[*i]);
                    *i += 1;
                }
                *i += 1;
            } else {
                break;
            }
        }
        t
    };
    let tail = tip(&mut i);
    let mut stem = String::new();
    while i < bytes.len() && matches!(bytes[i], '-' | '=' | '.' | ':' | '~') {
        stem.push(bytes[i]);
        i += 1;
    }
    let head = tip(&mut i);
    if stem.is_empty() && head.is_empty() && !tail.is_empty() {
        // `@{>}`: a lone tip is the head
        a.tail = String::new();
        a.head = tail;
    } else {
        a.tail = tail;
        a.head = head;
    }
    a.stem = if double && stem == "-" {
        "=".into()
    } else {
        stem
    };
}

/// Reads a label's position modifiers and its operand after `^`, `_` or `|`.
fn read_label(b: &Builder<'_>, toks: &[Tok], i: &mut usize) -> (Pos, Vec<NodeId>) {
    while matches!(toks.get(*i), Some(Tok::Sp)) {
        *i += 1;
    }
    let mut pos = Pos::Frac(0.5);
    loop {
        match toks.get(*i) {
            Some(Tok::Ch('-', _)) if has_operand_after(toks, *i + 1) => {
                pos = Pos::Mid;
                *i += 1;
            }
            Some(Tok::Ch('<', _)) if has_operand_after(toks, *i + 1) => {
                pos = match pos {
                    Pos::Start(k) => Pos::Start(k + 1),
                    _ => Pos::Start(1),
                };
                *i += 1;
            }
            Some(Tok::Ch('>', _)) if has_operand_after(toks, *i + 1) => {
                pos = match pos {
                    Pos::End(k) => Pos::End(k + 1),
                    _ => Pos::End(1),
                };
                *i += 1;
            }
            Some(Tok::Ch('(', _)) => {
                *i += 1;
                let s = chars_until(toks, i, ')');
                if let Ok(f) = s.trim().parse::<f64>() {
                    pos = Pos::Frac(f);
                }
            }
            _ => break,
        }
    }
    while matches!(toks.get(*i), Some(Tok::Sp)) {
        *i += 1;
    }
    match toks.get(*i) {
        Some(t @ (Tok::Grp(_) | Tok::Script(_) | Tok::Ch(..))) => {
            if matches!(t, Tok::Ch('[' | '@', _)) {
                return (pos, Vec::new());
            }
            *i += 1;
            (pos, label_nodes(b, t))
        }
        Some(Tok::Cs(id)) if !is_xy_command(b, *id) => {
            *i += 1;
            (pos, vec![*id])
        }
        _ => (pos, Vec::new()),
    }
}

/// Whether a label operand (not `[`, `@` or the end) follows position modifiers.
fn has_operand_after(toks: &[Tok], mut i: usize) -> bool {
    while let Some(t) = toks.get(i) {
        match t {
            Tok::Sp | Tok::Ch('-' | '<' | '>', _) => i += 1,
            Tok::Ch('[' | '@' | '^' | '_' | '|', _) => return false,
            _ => return true,
        }
    }
    false
}

impl Matrix {
    /// The tree dump line (golden format).
    pub(crate) fn dump(&self) -> String {
        let mut out = format!("XyMatrix spec={:?} rows={}", self.spec, self.rows.len());
        for (r, row) in self.rows.iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                for a in &cell.arrows {
                    use std::fmt::Write;
                    let _ = write!(out, " ({r},{c})->{:?} {}{}{}", a.to, a.tail, a.stem, a.head);
                    if let Some((up, d)) = &a.curve {
                        let _ = write!(out, " curve={}{d}", if *up { '^' } else { '_' });
                    }
                    if let Some(d) = &a.shift {
                        let _ = write!(out, " shift={d}");
                    }
                    for l in &a.labels {
                        let _ = write!(out, " label={:?}@{:?}", l.side, l.pos);
                    }
                    if a.twocell.is_some() {
                        out.push_str(" twocell");
                    }
                }
                if cell.shape != CellShape::Center {
                    use std::fmt::Write;
                    let _ = write!(out, " ({r},{c}):{:?}", cell.shape);
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use crate::testing::compile_body;

    /// SPEC §5.8: `\xymatrix` reads its setup, entries, arrows, styles and labels.
    #[test]
    fn s5_8_xy_reads_a_square() {
        let c = compile_body(
            "xy",
            r"\xymatrix@C=3pc{P\ar[r]^h\ar@{=}[d]_{k} & A\ar@{->>}[d]^-f\\ **[l]{B}\ar@/^1pc/[r]|(0.4){g} & C\ar@{^{(}->}[l]}",
        );
        assert!(c.codes().is_empty(), "{:?}", c.codes());
        let t = c.tree();
        assert!(t.contains("XyMatrix spec=\"@C=3pc\" rows=2"), "{t}");
        assert!(t.contains("(0,0)->(0, 1) -> label=Above@Frac(0.5)"), "{t}");
        assert!(t.contains("(0,0)->(1, 0) = label=Below@Frac(0.5)"), "{t}");
        assert!(t.contains("(0,1)->(1, 0) ->> label=Above@Mid"), "{t}");
        assert!(
            t.contains("(1,0)->(0, 1) -> curve=^1pc label=Break@Frac(0.4)"),
            "{t}"
        );
        assert!(t.contains("(1,0):Left"), "{t}");
        assert!(t.contains("(1,1)->(0, -1) ^(->"), "{t}");
    }

    /// SPEC §5.8: 2-cells, shifts, end positions and labels before the target.
    #[test]
    fn s5_8_xy_reads_twocells_and_shifts() {
        let c = compile_body(
            "xy",
            r"\xymatrix{a\rtwocell<10>^p_q{\alpha} & b\ar@<0.25em>^>>>{x}[l] \ar@{<-}[l]_<{y}}",
        );
        assert!(c.codes().is_empty(), "{:?}", c.codes());
        let t = c.tree();
        assert!(
            t.contains("(0,0)->(0, 1) -> label=Above@Frac(0.5) label=Below@Frac(0.5) twocell"),
            "{t}"
        );
        assert!(
            t.contains("(0,1)->(0, -1) -> shift=0.25em label=Above@End(3)"),
            "{t}"
        );
        assert!(t.contains("(0,1)->(0, -1) <- label=Below@Start(1)"), "{t}");
    }

    /// The (width, height, depth) in pt of every xy-pic box in the layout: the hboxes
    /// that hold strokes or formulas directly at the top of a matrix.
    fn xy_boxes(c: &crate::testing::Compiled) -> Option<Vec<(f64, f64, f64)>> {
        use folio_layout::{Node as L, Whatsit};
        fn walk(list: &[L], out: &mut Vec<(f64, f64, f64)>) {
            for n in list {
                if let L::HList(b) | L::VList(b) = n {
                    let strokes = b
                        .list
                        .iter()
                        .any(|x| matches!(x, L::Whatsit(w) if matches!(**w, Whatsit::Stroke(_))));
                    if strokes {
                        let pt = |s: folio_layout::Scaled| f64::from(s.0) / 65536.0;
                        out.push((pt(b.width), pt(b.height), pt(b.depth)));
                    } else {
                        walk(&b.list, out);
                    }
                }
            }
        }
        let r = c.resolved()?;
        let mut out = Vec::new();
        for p in &r.laid.pages {
            walk(&p.content.list, &mut out);
        }
        Some(out)
    }

    /// SPEC §5.8: an `\xymatrix` box is as wide, high and deep as pdflatex makes it
    /// (`\setbox0\hbox{\xymatrix{..}}\showthe\wd0` .. in text mode, xy-pic 3.8, 10pt).
    #[test]
    fn s5_8_xy_box_sizes_match_pdflatex() {
        // (matrix, wd, ht, dp) measured with pdflatex
        let cases: &[(&str, f64, f64, f64)] = &[
            (
                r"P\ar[r]^h\ar[d]_k & A\ar[d]^f\\ B\ar[r]_g & C",
                59.07889,
                10.8611,
                47.2083,
            ),
            (r"A\ar[d] & B\\ C & D", 52.41943, 7.33331, 42.33331),
            (r"x\ar[d] \\ xx", 17.43054, 4.80554, 39.80554),
            (r"**[l]{xxxxxxxxxx}\ar[r] & A", 127.07631, 7.33331, 5.5),
            (r"A\ar[dr]^{XXXXXXXX} & \\ & A", 87.7648, 7.33331, 42.33331),
            (r"A\ar@/^40pt/[r]^{f} & A", 51.00002, 52.2222, 5.5),
            (r"A\ar@<1em>[r]^{f} & A", 51.00002, 22.22221, 5.5),
            (r"A\ar[r]^{g} & A", 51.00002, 10.37498, 5.5),
            (
                r"A\ar[rr]^-{XXXXXXXXXXXXXXXXXXXX} & & A",
                148.04224,
                10.78334,
                5.5,
            ),
        ];
        let mut body = String::new();
        for (m, ..) in cases {
            body.push_str("\\noindent\\xymatrix{");
            body.push_str(m);
            body.push_str("}\n\n");
        }
        let c = compile_body("amsmath,xy", &body);
        assert!(c.codes().is_empty(), "{:?}", c.codes());
        let Some(got) = xy_boxes(&c) else {
            return;
        };
        assert_eq!(got.len(), cases.len(), "{got:?}");
        for ((m, w, h, d), (gw, gh, gd)) in cases.iter().zip(got) {
            assert!(
                (gw - w).abs() < 0.02 && (gh - h).abs() < 0.02 && (gd - d).abs() < 0.02,
                "{m}: folio {gw:.5} {gh:.5} {gd:.5}, pdflatex {w} {h} {d}"
            );
        }
    }
}
