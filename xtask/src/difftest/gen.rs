//! The document generators of `cargo xtask difftest`: random but valid LaTeX documents,
//! one generator per *area* (`floats`, `vspace`, `chapters`), reproducible from a seed
//! (an own `SplitMix64` [`Rng`], so a seed means the same document on every machine and
//! toolchain).
//!
//! Every generated document carries *marker words* where the area's constructs start
//! and end: a kind (capital letter plus lower-case letters) and a number unique in the
//! document, ending in `q` (`P12q` a paragraph, `Z13q` the end of a long text, `Ia14q`
//! a first-level `itemize` item, `S3q` a section head, `F2q` a caption; the full list is
//! [`KINDS`]). The comparison (`compare.rs`) finds these words in both PDFs and
//! localises a spacing error to the pair of consecutive markers around it, so the kinds
//! name the construct. Blocks of the body are separated by blank lines and contain no
//! blank line themselves, so the reducer can delete blocks, then lines.
//!
//! The first line of a document is `% difftest area=<a> seed=<n> cols=<1|2>`; `cols`
//! tells the comparison whether to split pages into columns.
//!
//! Does not own: compiling and comparing (`mod.rs`, `compare.rs`), reduction
//! (`reduce.rs`).

use std::fmt::Write as _;

/// A generator: the document of a seed.
pub type Generator = fn(u64) -> Doc;

/// The areas, with their generators.
pub const AREAS: &[(&str, Generator, &str)] = &[
    (
        "floats",
        floats,
        "figure/table/figure* placement, footnotes, \\clearpage (float round)",
    ),
    (
        "vspace",
        vspace,
        "headings, lists, displays, theorems, quotes, skips, footnotes, minipages",
    ),
    (
        "chapters",
        chapters,
        "chapter heads (one/two column, starred, appendix), parts",
    ),
    (
        "paragraphs",
        paragraphs,
        "line breaks of random paragraphs: font setups x microtype (no markers)",
    ),
    (
        "math",
        math,
        "inline and display formulas x math font package x size: marker x/y, line breaks",
    ),
];

/// The marker kinds and what they mark (documentation and the report's legend).
pub const KINDS: &[(&str, &str)] = &[
    ("P", "paragraph start"),
    ("Z", "end of a long text (its last line)"),
    ("B", "text just before a display"),
    ("A", "text continuing after a display"),
    ("S", "\\section"),
    ("Ss", "\\subsection"),
    ("Sss", "\\subsubsection"),
    ("Pa", "\\paragraph"),
    ("Sp", "\\subparagraph"),
    ("Ch", "\\chapter"),
    ("Cs", "\\chapter*"),
    ("Ap", "appendix \\chapter or \\section"),
    ("Pt", "\\part"),
    ("Ia", "itemize item (a..d = depth)"),
    ("Ea", "enumerate item (a..d = depth)"),
    ("La", "description item label (a..d = depth)"),
    ("Ip", "second paragraph of an item"),
    ("Ir", "item text after a nested list"),
    ("T", "theorem-like head"),
    ("Pf", "proof"),
    ("Q", "quote"),
    ("Qn", "quotation"),
    ("V", "verse line"),
    ("C", "center/flushleft/flushright line"),
    ("N", "footnote text"),
    ("M", "minipage"),
    ("F", "float caption"),
    ("W", "text after an in-paragraph float"),
    ("Ti", "two-column title (\\twocolumn[..])"),
    ("Br", "text after a \\\\[..] line break"),
];

/// A generated document.
#[derive(Debug, Clone)]
pub struct Doc {
    pub area: &'static str,
    pub seed: u64,
    /// The document; its first line says whether it has two columns.
    pub tex: String,
}

/// `SplitMix64`: tiny, well-mixed, stable across platforms.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        let mut r = Rng(seed.wrapping_mul(0x2545_f491_4f6c_dd1d) ^ 0x9e37_79b9_7f4a_7c15);
        r.next();
        r
    }
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    /// Uniform in `0..n` (`n > 0`).
    pub fn below(&mut self, n: usize) -> usize {
        // n is small; the modulo bias is irrelevant here
        usize::try_from(self.next() % n as u64).unwrap_or(0)
    }
    /// Uniform in `a..=b`.
    pub fn range(&mut self, a: usize, b: usize) -> usize {
        a + self.below(b - a + 1)
    }
    /// True with probability `p`.
    pub fn chance(&mut self, p: f64) -> bool {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64 * 1.0 < p
    }
    pub fn pick<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
        &xs[self.below(xs.len())]
    }
}

const WORDS: &[&str] = &[
    "alpha", "beta", "gamma", "delta", "epsilon", "zeta", "theta", "iota", "kappa", "lambda",
    "omicron", "sigma", "tau", "upsilon", "omega", "river", "stone", "cloud", "forest", "meadow",
    "harbor", "valley", "summit", "canyon", "island",
];

/// `n` random words, `a <= n <= b`.
fn words(r: &mut Rng, a: usize, b: usize) -> String {
    let n = r.range(a, b);
    let mut s = String::new();
    for i in 0..n {
        if i > 0 {
            s.push(' ');
        }
        let w: &&str = r.pick(WORDS);
        s.push_str(w);
    }
    s
}

/// Marker numbering: unique in a document.
#[derive(Default)]
struct Ids(usize);

impl Ids {
    fn m(&mut self, kind: &str) -> String {
        self.0 += 1;
        format!("{kind}{}q", self.0)
    }
    /// `words` of `a..=b`, with an end marker `Z..q` when long enough to wrap.
    fn text(&mut self, r: &mut Rng, a: usize, b: usize) -> String {
        let w = words(r, a, b);
        if w.split(' ').count() > 10 {
            format!("{w} {}", self.m("Z"))
        } else {
            w
        }
    }
}

fn header(area: &str, seed: u64, cols: u8) -> String {
    format!("% difftest area={area} seed={seed} cols={cols}\n")
}

fn assemble(area: &'static str, seed: u64, cols: u8, pre: &[String], body: &[String]) -> Doc {
    let mut tex = header(area, seed, cols);
    for l in pre {
        tex.push_str(l);
        tex.push('\n');
    }
    tex.push_str("\\begin{document}\n");
    tex.push_str(&body.join("\n\n"));
    tex.push_str("\n\\end{document}\n");
    Doc { area, seed, tex }
}

/// The float round's generator (random paragraphs with `figure`/`table`/`figure*` of
/// random heights and specifiers, floats in paragraphs, footnotes, `\clearpage`,
/// sections; article/report/book, 10–12pt, one and two columns, float parameters).
pub fn floats(seed: u64) -> Doc {
    let r = &mut Rng::new(seed);
    let ids = &mut Ids::default();
    let cls = *r.pick(&["article", "article", "report", "book"]);
    let size = *r.pick(&["10pt", "11pt", "12pt"]);
    let two = r.chance(0.5);
    let mut opts = vec![size.to_string()];
    if two {
        opts.push("twocolumn".into());
    }
    if r.chance(0.3) {
        opts.push("twoside".into());
    }
    let mut pre = vec![format!("\\documentclass[{}]{{{cls}}}", opts.join(","))];
    let mut pk = Vec::new();
    if r.chance(0.3) {
        pk.push("float");
    }
    if r.chance(0.3) {
        pk.push("placeins");
    }
    if two && r.chance(0.3) {
        pk.push("dblfloatfix");
    }
    if r.chance(0.2) {
        pk.push("amsmath");
    }
    for p in &pk {
        pre.push(format!("\\usepackage{{{p}}}"));
    }
    if r.chance(0.3) {
        pre.push(format!(
            "\\renewcommand{{\\topfraction}}{{0.{}}}",
            r.range(5, 9)
        ));
    }
    if r.chance(0.3) {
        pre.push(format!(
            "\\renewcommand{{\\bottomfraction}}{{0.{}}}",
            r.range(3, 8)
        ));
    }
    if r.chance(0.3) {
        pre.push(format!(
            "\\renewcommand{{\\textfraction}}{{0.{}}}",
            r.range(1, 3)
        ));
    }
    if r.chance(0.3) {
        pre.push(format!(
            "\\renewcommand{{\\floatpagefraction}}{{0.{}}}",
            r.range(5, 9)
        ));
    }
    if r.chance(0.2) {
        pre.push(format!("\\setcounter{{topnumber}}{{{}}}", r.range(1, 4)));
    }
    if r.chance(0.2) {
        pre.push(format!("\\setcounter{{bottomnumber}}{{{}}}", r.range(0, 2)));
    }
    if r.chance(0.15) {
        pre.push(format!("\\setcounter{{totalnumber}}{{{}}}", r.range(2, 5)));
    }
    if r.chance(0.2) {
        pre.push(format!(
            "\\setlength{{\\textfloatsep}}{{{}pt plus 2pt minus 2pt}}",
            r.range(8, 20)
        ));
    }
    if r.chance(0.2) {
        pre.push(format!(
            "\\setlength{{\\parskip}}{{{}pt plus 1pt}}",
            r.range(0, 6)
        ));
    }
    if r.chance(0.2) {
        pre.push(
            if r.chance(0.5) {
                "\\flushbottom"
            } else {
                "\\raggedbottom"
            }
            .into(),
        );
    }
    let mut body: Vec<String> = Vec::new();
    if two && r.chance(0.3) {
        body.push(format!(
            "\\twocolumn[{{\\centering\\Large {} {}\\par\\vspace{{{}pt}}}}]",
            ids.m("Ti"),
            words(r, 2, 6),
            r.range(10, 120)
        ));
    }
    let mut nf = 0;
    for _ in 0..r.range(15, 50) {
        let mut p = format!("{} {}", ids.m("P"), words(r, 15, 150));
        if r.chance(0.15) {
            let note = format!("word\\footnote{{{} {}}}", ids.m("N"), words(r, 4, 60));
            let mut ws: Vec<String> = p.split(' ').map(str::to_string).collect();
            let at = r.range(2, 40).min(ws.len());
            ws.insert(at, note);
            p = ws.join(" ");
        }
        if r.chance(0.08) {
            let _ = write!(
                p,
                "\n\\begin{{equation}} a_{{{}}} = b + c \\end{{equation}}\n{}",
                r.range(1, 99),
                words(r, 5, 30)
            );
        }
        if r.chance(0.06) {
            let _ = write!(
                p,
                "\n\\begin{{itemize}}\\item {}\\item {}\\end{{itemize}}\n",
                words(r, 5, 30),
                words(r, 5, 30)
            );
        }
        p.push('.');
        body.push(p);
        let x = r.below(1000);
        if x < 330 {
            nf += 1;
            let env = *r.pick(&["figure", "table"]);
            let star = two && r.chance(0.25);
            let mut specs = vec![
                "", "[t]", "[b]", "[h]", "[htb]", "[htbp]", "[!t]", "[!htbp]", "[p]", "[tb]",
                "[ht]", "[!h]", "[tp]", "[!b]", "[hbp]",
            ];
            if pk.contains(&"float") {
                specs.extend(["[H]", "[H]"]);
            }
            let mut spec = *r.pick(&specs);
            if star {
                let last = if pk.contains(&"dblfloatfix") {
                    "[b]"
                } else {
                    "[p]"
                };
                spec = *r.pick(&["", "[t]", "[!t]", "[tp]", last]);
            }
            let h = r.range(20, 380);
            let e = format!("{env}{}", if star { "*" } else { "" });
            let inpar = r.chance(0.3);
            let fl = format!(
                "\\begin{{{e}}}{spec}\\centering\\rule{{0.5\\linewidth}}{{{h}pt}}\\caption{{{}}}\\end{{{e}}}",
                ids.m("F")
            );
            let _ = nf;
            if inpar {
                let last = body.pop().unwrap_or_default();
                let last = last.strip_suffix('.').unwrap_or(&last).to_string();
                body.push(format!("{last} {fl} {}.", ids.m("W")));
            } else {
                body.push(fl);
            }
        } else if x < 360 {
            let b = if pk.contains(&"placeins") {
                *r.pick(&["\\clearpage", "\\newpage", "\\FloatBarrier"])
            } else {
                *r.pick(&["\\clearpage", "\\newpage", "\\clearpage"])
            };
            body.push(b.into());
        } else if x < 430 {
            if cls != "article" && r.chance(0.3) {
                body.push(format!("\\chapter{{{}}}", ids.m("Ch")));
            } else {
                body.push(format!("\\section{{{} {}}}", ids.m("S"), words(r, 0, 3)));
            }
        } else if x < 450 {
            body.push(format!("\\subsection{{{}}}", ids.m("Ss")));
        } else if x < 460 && !two {
            let n = i64::try_from(r.range(0, 50)).unwrap_or(0);
            body.push(format!("\\enlargethispage{{{}pt}}", n - 20));
        }
    }
    assemble("floats", seed, if two { 2 } else { 1 }, &pre, &body)
}

/// The class line of a vspace/chapters document: (preamble, two-column, family).
struct Class {
    pre: Vec<String>,
    two: bool,
    family: &'static str,
}

fn standard_class(r: &mut Rng, families: &[&'static str]) -> Class {
    let family = *r.pick(families);
    let size = *r.pick(&["10pt", "11pt", "12pt"]);
    let mut opts = vec![size.to_string()];
    let mut two = r.chance(0.5);
    match family {
        "IEEEtran" => {
            opts = vec![(*r.pick(&["conference", "journal"])).to_string()];
            if r.chance(0.2) {
                opts.push("onecolumn".into());
                two = false;
            } else {
                two = true;
            }
        }
        "revtex4-2" => {
            // folio models revtex's `aps,prl,reprint` (two columns) only
            two = true;
            opts = vec!["aps".into(), "prl".into(), "reprint".into()];
        }
        _ => {
            if two {
                opts.push("twocolumn".into());
            }
            if r.chance(0.25) {
                opts.push("twoside".into());
            }
        }
    }
    Class {
        pre: vec![format!("\\documentclass[{}]{{{family}}}", opts.join(","))],
        two,
        family,
    }
}

/// A list environment with items, nested up to depth 4 (`depth` 0-based); one line per
/// item and per `\begin`/`\end`.
fn list(r: &mut Rng, ids: &mut Ids, depth: usize, out: &mut Vec<String>) {
    let env = *r.pick(&["itemize", "enumerate", "description"]);
    let lvl = ["a", "b", "c", "d"][depth];
    let kind = match env {
        "itemize" => "I",
        "enumerate" => "E",
        _ => "L",
    };
    out.push(format!("\\begin{{{env}}}"));
    for _ in 0..r.range(1, 4) {
        let m = ids.m(&format!("{kind}{lvl}"));
        let t = if r.chance(0.5) {
            ids.text(r, 2, 8)
        } else {
            ids.text(r, 12, 50)
        };
        if env == "description" {
            out.push(format!("\\item[{m}] {t}"));
        } else {
            out.push(format!("\\item {m} {t}"));
        }
        if r.chance(0.15) {
            out.push(format!("\\par {} {}", ids.m("Ip"), ids.text(r, 3, 30)));
        }
        if depth < 3 && r.chance(0.25) {
            list(r, ids, depth + 1, out);
            if r.chance(0.4) {
                out.push(format!("{} {}", ids.m("Ir"), ids.text(r, 3, 20)));
            }
        }
    }
    out.push(format!("\\end{{{env}}}"));
}

/// A display: (environment lines, needs amsmath).
fn display(r: &mut Rng, ams: bool) -> Vec<String> {
    let n = r.range(1, 99);
    let tall = r.chance(0.25);
    let lhs = if tall {
        format!("a_{{{n}}} = \\frac{{b}}{{c + d}}")
    } else {
        format!("a_{{{n}}} = b + c")
    };
    let mut choices = vec!["brackets", "equation", "displaymath"];
    if ams {
        choices.extend(["equation*", "align", "align*", "gather", "multline"]);
    }
    match *r.pick(&choices) {
        "brackets" => vec!["\\[".into(), lhs, "\\]".into()],
        "displaymath" => vec![
            "\\begin{displaymath}".into(),
            lhs,
            "\\end{displaymath}".into(),
        ],
        e @ ("equation" | "equation*") => {
            vec![format!("\\begin{{{e}}}"), lhs, format!("\\end{{{e}}}")]
        }
        e @ ("align" | "align*") => {
            let mut v = vec![format!("\\begin{{{e}}}")];
            let rows = r.range(1, 3);
            for i in 0..rows {
                let end = if i + 1 < rows { " \\\\" } else { "" };
                v.push(format!("x_{{{i}}} &= y + {n}{end}"));
            }
            v.push(format!("\\end{{{e}}}"));
            v
        }
        "gather" => vec![
            "\\begin{gather}".into(),
            format!("{lhs} \\\\"),
            "u = v".into(),
            "\\end{gather}".into(),
        ],
        _ => vec![
            "\\begin{multline}".into(),
            "a + b + c + d + e + f + g \\\\".into(),
            "= h + i + j + k".into(),
            "\\end{multline}".into(),
        ],
    }
}

/// The vertical-spacing generator: headings of every level, lists, displays,
/// theorem-likes and proofs, quote/quotation/verse, center/flushleft, explicit skips,
/// footnotes and minipages, in the standard classes (10–12pt, one and two columns) and
/// IEEEtran/revtex.
pub fn vspace(seed: u64) -> Doc {
    let r = &mut Rng::new(seed);
    let ids = &mut Ids::default();
    let c = standard_class(
        r,
        &[
            "article",
            "article",
            "article",
            "report",
            "book",
            "IEEEtran",
            "revtex4-2",
        ],
    );
    let mut pre = c.pre.clone();
    let revtex = c.family == "revtex4-2";
    let ams = r.chance(0.6);
    let amsthm = ams && r.chance(0.5);
    if ams {
        pre.push("\\usepackage{amsmath}".into());
    }
    if amsthm {
        pre.push("\\usepackage{amsthm}".into());
    }
    let mut theorems = vec!["theorem", "lemma"];
    pre.push("\\newtheorem{theorem}{Theorem}".into());
    pre.push("\\newtheorem{lemma}[theorem]{Lemma}".into());
    if amsthm {
        pre.push("\\theoremstyle{definition}\\newtheorem{definition}{Definition}".into());
        pre.push("\\theoremstyle{remark}\\newtheorem{remark}{Remark}".into());
        theorems.extend(["definition", "remark"]);
    }
    if r.chance(0.15) {
        pre.push(format!(
            "\\setlength{{\\parskip}}{{{}pt plus 1pt}}",
            r.range(1, 6)
        ));
    }
    if r.chance(0.1) {
        pre.push(format!("\\linespread{{1.{}}}", r.range(1, 5)));
    }
    // natural spacing localises a difference to its construct; flushbottom (the
    // two-column and twoside default) spreads it over the column, and so does the
    // shrink of a column that is a little too full: most documents are one tall page
    if r.chance(0.85) {
        pre.push("\\raggedbottom".into());
    }
    if r.chance(0.6) {
        pre.push("\\setlength{\\textheight}{8000pt}\\setlength{\\pdfpageheight}{8200pt}".into());
    }
    let chapters = matches!(c.family, "report" | "book");
    let mut heads = vec!["section", "subsection", "subsubsection", "paragraph"];
    if !revtex && c.family != "IEEEtran" {
        heads.push("subparagraph");
    }
    let mut body: Vec<String> = Vec::new();
    for _ in 0..r.range(12, 40) {
        let x = r.below(100);
        let mut lead = String::new();
        // a paragraph that a list/display/environment may continue
        if r.chance(0.5) {
            lead = format!("{} {}", ids.m("P"), ids.text(r, 2, 40));
        }
        let block = match x {
            0..=14 => {
                let mut p = format!("{} {}", ids.m("P"), ids.text(r, 5, 80));
                if !revtex && r.chance(0.15) {
                    let note = format!("word\\footnote{{{} {}}}", ids.m("N"), ids.text(r, 3, 40));
                    p = format!("{p} {note} {}", words(r, 2, 15));
                }
                if r.chance(0.08) {
                    p = format!(
                        "{p} \\vspace{{{}pt}} {} {}",
                        r.range(2, 20),
                        words(r, 3, 30),
                        ids.m("Z")
                    );
                }
                if r.chance(0.1) {
                    p = format!("\\noindent {p}");
                }
                lead.clear();
                p
            }
            15..=26 => {
                let h = *r.pick(&heads);
                let star = if r.chance(0.15) { "*" } else { "" };
                let kind = match h {
                    "section" => "S",
                    "subsection" => "Ss",
                    "subsubsection" => "Sss",
                    "paragraph" => "Pa",
                    _ => "Sp",
                };
                let mut s = format!("\\{h}{star}{{{} {}}}", ids.m(kind), words(r, 0, 4));
                if r.chance(0.6) {
                    let _ = write!(s, "\n{} {}", ids.m("P"), ids.text(r, 3, 40));
                }
                lead.clear();
                s
            }
            27..=29 if chapters => {
                lead.clear();
                format!("\\chapter{{{} {}}}", ids.m("Ch"), words(r, 0, 3))
            }
            27..=44 => {
                let mut v = Vec::new();
                list(r, ids, 0, &mut v);
                if r.chance(0.4) {
                    v.push(format!("{} {}", ids.m("P"), ids.text(r, 2, 30)));
                }
                v.join("\n")
            }
            45..=59 => {
                // the text before a display: short line or full paragraph
                let before = if r.chance(0.5) {
                    format!("{} {}", words(r, 1, 3), ids.m("B"))
                } else {
                    format!("{} {}", ids.text(r, 15, 50), ids.m("B"))
                };
                lead = if lead.is_empty() {
                    format!("{} {before}", ids.m("P"))
                } else {
                    format!("{lead} {before}")
                };
                let mut v = display(r, ams);
                if r.chance(0.7) {
                    v.push(format!("{} {}", ids.m("A"), ids.text(r, 1, 30)));
                }
                v.join("\n")
            }
            60..=67 => {
                let th = *r.pick(&theorems);
                let opt = if r.chance(0.3) {
                    format!("[{}]", words(r, 1, 2))
                } else {
                    String::new()
                };
                let mut v = vec![format!(
                    "\\begin{{{th}}}{opt} {} {}",
                    ids.m("T"),
                    ids.text(r, 3, 50)
                )];
                if r.chance(0.2) {
                    v.push(format!("\\par {} {}", ids.m("P"), ids.text(r, 3, 20)));
                }
                v.push(format!("\\end{{{th}}}"));
                if amsthm && r.chance(0.5) {
                    v.push(format!(
                        "\\begin{{proof}} {} {}",
                        ids.m("Pf"),
                        ids.text(r, 3, 40)
                    ));
                    v.push("\\end{proof}".into());
                }
                v.join("\n")
            }
            68..=75 => {
                let env = *r.pick(&["quote", "quotation", "verse"]);
                let mut v = vec![format!("\\begin{{{env}}}")];
                match env {
                    "verse" => {
                        let n = r.range(1, 4);
                        for i in 0..n {
                            let end = if i + 1 < n { " \\\\" } else { "" };
                            v.push(format!("{} {}{end}", ids.m("V"), words(r, 2, 8)));
                        }
                    }
                    "quote" => v.push(format!("{} {}", ids.m("Q"), ids.text(r, 3, 50))),
                    _ => {
                        v.push(format!("{} {}", ids.m("Qn"), ids.text(r, 3, 50)));
                        if r.chance(0.3) {
                            v.push(format!("\\par {} {}", ids.m("Qn"), ids.text(r, 3, 30)));
                        }
                    }
                }
                v.push(format!("\\end{{{env}}}"));
                v.join("\n")
            }
            76..=80 => {
                let env = *r.pick(&["center", "flushleft", "flushright"]);
                let n = r.range(1, 3);
                let mut v = vec![format!("\\begin{{{env}}}")];
                for i in 0..n {
                    let end = if i + 1 < n { " \\\\" } else { "" };
                    v.push(format!("{} {}{end}", ids.m("C"), words(r, 1, 6)));
                }
                v.push(format!("\\end{{{env}}}"));
                v.join("\n")
            }
            81..=88 => {
                lead.clear();
                let skip = match r.below(7) {
                    0 => "\\smallskip".to_string(),
                    1 => "\\medskip".to_string(),
                    2 => "\\bigskip".to_string(),
                    3 => format!("\\vspace*{{{}pt}}", r.range(2, 30)),
                    4 => "\\par".to_string(),
                    _ => format!(
                        "\\vspace{{{}pt}}",
                        i64::try_from(r.range(1, 40)).unwrap_or(0) - 6
                    ),
                };
                format!("{skip}\n{} {}", ids.m("P"), ids.text(r, 3, 40))
            }
            89..=94 => {
                lead.clear();
                let pos = *r.pick(&["[t]", "[b]", "[c]", ""]);
                let w1 = r.range(3, 6);
                let w2 = r.range(3, 6);
                format!(
                    "\\noindent\\begin{{minipage}}{pos}{{0.{w1}\\linewidth}}\n{} {}\n\\end{{minipage}}\\hfill\\begin{{minipage}}{pos}{{0.{w2}\\linewidth}}\n{} {}\n\\end{{minipage}}\n\n{} {}",
                    ids.m("M"),
                    ids.text(r, 2, 30),
                    ids.m("M"),
                    ids.text(r, 2, 30),
                    ids.m("P"),
                    ids.text(r, 3, 30)
                )
            }
            _ => {
                lead.clear();
                format!(
                    "{} {} \\\\[{}pt] {} {}",
                    ids.m("P"),
                    words(r, 3, 12),
                    r.range(0, 12),
                    ids.m("Br"),
                    ids.text(r, 3, 30)
                )
            }
        };
        if lead.is_empty() {
            body.push(block);
        } else {
            body.push(format!("{lead}\n{block}"));
        }
    }
    // a display or list block may contain an inner blank line (the minipage block)
    let body: Vec<String> = body
        .iter()
        .flat_map(|b| b.split("\n\n").map(str::to_string).collect::<Vec<_>>())
        .collect();
    assemble("vspace", seed, if c.two { 2 } else { 1 }, &pre, &body)
}

/// The chapter-head generator: `\chapter`, `\chapter*`, `\appendix`, `\part` in report
/// and book, one and two columns, oneside/twoside, openany/openright, with sections
/// and short paragraphs between them.
pub fn chapters(seed: u64) -> Doc {
    let r = &mut Rng::new(seed);
    let ids = &mut Ids::default();
    let cls = *r.pick(&["report", "book"]);
    let size = *r.pick(&["10pt", "11pt", "12pt"]);
    let two = r.chance(0.5);
    let mut opts = vec![size.to_string()];
    if two {
        opts.push("twocolumn".into());
    }
    if r.chance(0.4) {
        opts.push((*r.pick(&["oneside", "twoside"])).to_string());
    }
    if r.chance(0.4) {
        opts.push((*r.pick(&["openany", "openright"])).to_string());
    }
    let mut pre = vec![format!("\\documentclass[{}]{{{cls}}}", opts.join(","))];
    if r.chance(0.2) {
        pre.push(format!("\\setlength{{\\parskip}}{{{}pt}}", r.range(1, 5)));
    }
    if r.chance(0.2) {
        pre.push(format!(
            "\\pagestyle{{{}}}",
            r.pick(&["plain", "empty", "headings"])
        ));
    }
    if r.chance(0.75) {
        pre.push("\\raggedbottom".into());
    }
    let mut body: Vec<String> = Vec::new();
    let mut appendix = false;
    for i in 0..r.range(6, 22) {
        let x = r.below(100);
        let chapter = |r: &mut Rng, ids: &mut Ids, appendix: bool| {
            let star = r.chance(0.2);
            let kind = if star {
                "Cs"
            } else if appendix {
                "Ap"
            } else {
                "Ch"
            };
            let long = r.chance(0.2);
            let title = words(r, 0, if long { 12 } else { 3 });
            format!(
                "\\chapter{}{{{} {title}}}",
                if star { "*" } else { "" },
                ids.m(kind)
            )
        };
        let block = match x {
            _ if i == 0 => chapter(r, ids, false),
            0..=24 => chapter(r, ids, appendix),
            25..=27 if !appendix && i > 3 => {
                appendix = true;
                format!("\\appendix\n{}", chapter(r, ids, true))
            }
            28..=30 if !appendix => format!(
                "\\part{}{{{} {}}}",
                if r.chance(0.3) { "*" } else { "" },
                ids.m("Pt"),
                words(r, 0, 3)
            ),
            31..=45 => format!(
                "\\section{}{{{} {}}}",
                if r.chance(0.15) { "*" } else { "" },
                ids.m(if appendix { "Ap" } else { "S" }),
                words(r, 0, 4)
            ),
            46..=52 => format!("\\subsection{{{} {}}}", ids.m("Ss"), words(r, 0, 4)),
            53..=56 => "\\clearpage".to_string(),
            _ => {
                let mut p = format!("{} {}", ids.m("P"), ids.text(r, 5, 120));
                if r.chance(0.1) {
                    p = format!(
                        "{p}\\footnote{{{} {}}} {}",
                        ids.m("N"),
                        words(r, 3, 20),
                        words(r, 2, 10)
                    );
                }
                p
            }
        };
        body.push(block);
        if r.chance(0.6) {
            body.push(format!("{} {}", ids.m("P"), ids.text(r, 5, 60)));
        }
    }
    assemble("chapters", seed, if two { 2 } else { 1 }, &pre, &body)
}

/// Font setups of the `paragraphs` area: (name, preamble).
const SETUPS: &[(&str, &str)] = &[
    ("cm", "\\documentclass{article}"),
    ("cm-11", "\\documentclass[11pt]{article}"),
    ("cm-12", "\\documentclass[12pt]{article}"),
    ("cm-mt", "\\documentclass{article}\\usepackage{microtype}"),
    ("lm-t1", "\\documentclass{article}\\usepackage[T1]{fontenc}\\usepackage{lmodern}"),
    ("lm-t1-mt", "\\documentclass{article}\\usepackage[T1]{fontenc}\\usepackage{lmodern}\\usepackage{microtype}"),
    ("times", "\\documentclass{article}\\usepackage{times}"),
    ("times-mt", "\\documentclass{article}\\usepackage[T1]{fontenc}\\usepackage{times}\\usepackage{microtype}"),
    ("newtx", "\\documentclass{article}\\usepackage[T1]{fontenc}\\usepackage{newtxtext,newtxmath}"),
    ("newtx-mt", "\\documentclass{article}\\usepackage[T1]{fontenc}\\usepackage{newtxtext,newtxmath}\\usepackage{microtype}"),
    ("libertine-mt", "\\documentclass{article}\\usepackage[T1]{fontenc}\\usepackage{libertine}\\usepackage{microtype}"),
    ("palatino-mt", "\\documentclass{article}\\usepackage[T1]{fontenc}\\usepackage{mathpazo}\\usepackage{microtype}"),
    ("helvet", "\\documentclass{article}\\usepackage[T1]{fontenc}\\usepackage{helvet}\\renewcommand\\familydefault{\\sfdefault}"),
    ("two-col", "\\documentclass[twocolumn]{article}\\usepackage{times}"),
    ("two-col-12", "\\documentclass[12pt,twocolumn]{article}"),
    ("ragged", "\\documentclass{article}\\AtBeginDocument{\\raggedright}"),
];

const LONG_WORDS: &[&str] = &[
    "interpretation",
    "configuration",
    "approximately",
    "representation",
    "nevertheless",
    "independently",
    "characteristic",
    "consideration",
    "establishment",
    "investigation",
    "differential",
    "probabilistic",
    "transformation",
    "equilibrium",
    "architecture",
    "measurement",
    "environment",
    "significant",
    "development",
    "performance",
    "distribution",
    "experimental",
    "preliminary",
    "theoretical",
    "constraint",
    "algorithm",
    "framework",
    "evaluation",
    "structure",
    "parameter",
    "boundary",
    "the",
    "of",
    "and",
    "a",
    "to",
    "in",
    "is",
    "for",
    "on",
    "with",
    "as",
    "by",
    "we",
    "it",
    "model",
    "data",
    "result",
    "method",
    "value",
    "point",
    "space",
    "field",
    "order",
    "class",
];

/// The line-breaking generator: random paragraphs (long and short words, numbers,
/// punctuation, `\emph`/`\textbf` runs, hyphenated compounds) under one of [`SETUPS`]
/// (fonts, sizes, microtype, two columns, ragged right). Compared by paragraph line
/// breaks (`conform/parbreak.rs`), not by markers.
pub fn paragraphs(seed: u64) -> Doc {
    let r = &mut Rng::new(seed);
    let (name, pre) = *r.pick(SETUPS);
    let mut body = Vec::new();
    for _ in 0..r.range(4, 10) {
        let n = r.range(25, 120);
        let mut ws: Vec<String> = Vec::new();
        let mut cap = true;
        for _ in 0..n {
            let mut w = (*r.pick(LONG_WORDS)).to_string();
            if cap {
                let mut c = w.chars();
                w = c
                    .next()
                    .map(|f| f.to_uppercase().chain(c).collect())
                    .unwrap_or(w);
                cap = false;
            }
            match r.below(100) {
                0 | 1 => w = r.range(1, 2000).to_string(),
                2 | 3 => w = format!("\\emph{{{w}}}"),
                4 => w = format!("\\textbf{{{w}}}"),
                5 => w = format!("{w}-{}", r.pick(LONG_WORDS)),
                _ => {}
            }
            match r.below(200) {
                0..=13 => {
                    w.push('.');
                    cap = true;
                }
                14..=23 => w.push(','),
                24..=25 => w.push(';'),
                26 => w = format!("({w})"),
                _ => {}
            }
            ws.push(w);
        }
        body.push(format!(
            "{}.",
            ws.join(" ").trim_end_matches(['.', ',', ';'])
        ));
    }
    let mut tex = format!("% difftest area=paragraphs seed={seed} setup={name} cols=1\n{pre}\n");
    tex.push_str("\\begin{document}\n");
    tex.push_str(&body.join("\n\n"));
    tex.push_str("\n\\end{document}\n");
    Doc {
        area: "paragraphs",
        seed,
        tex,
    }
}

/// The math font setups of area `math`: (name, preamble, class sizes). The
/// preambles load the packages the way papers do (SPEC §6.5).
pub const MATH_SETUPS: &[(&str, &str, &[u8])] = &[
    ("cm", "\\usepackage{amsmath,amssymb}", &[10, 11, 12]),
    (
        "newtx",
        "\\usepackage{amsmath,amssymb}\n\\usepackage{newtxtext}\n\\usepackage{newtxmath}",
        &[10, 11, 12],
    ),
    ("newtxmath", "\\usepackage{amsmath,amssymb}\n\\usepackage{newtxmath}", &[10]),
    // acmart's font block in an article (acmart's own page layout is not what this
    // area tests; the AAMAS/ACM papers check the class)
    (
        "acmfonts",
        "\\usepackage{amsmath,amssymb}\n\\usepackage[T1]{fontenc}\n\\usepackage[tt=false, type1=true]{libertine}\n\\usepackage[varqu]{zi4}\n\\usepackage[libertine]{newtxmath}",
        &[10],
    ),
    ("mathptmx", "\\usepackage{amsmath,amssymb}\n\\usepackage{mathptmx}", &[10, 11]),
    ("mathpazo", "\\usepackage{amsmath,amssymb}\n\\usepackage{mathpazo}", &[10, 11]),
    (
        "newpx",
        "\\usepackage{amsmath,amssymb}\n\\usepackage{newpxtext}\n\\usepackage{newpxmath}",
        &[10, 11],
    ),
    ("txfonts", "\\usepackage{amsmath,amssymb}\n\\usepackage{txfonts}", &[10]),
    ("pxfonts", "\\usepackage{amsmath,amssymb}\n\\usepackage{pxfonts}", &[10]),
    (
        "libertinust1math",
        "\\usepackage{amsmath,amssymb}\n\\usepackage{libertine}\n\\usepackage{libertinust1math}",
        &[10],
    ),
    ("kpfonts", "\\usepackage{amsmath,amssymb}\n\\usepackage{kpfonts}", &[10]),
];

/// The formula kinds of area `math` (the marker after a formula is `M<kind><n>q`).
const MATH_KINDS: &[&str] = &[
    "plain", "script", "frac", "sqrt", "sum", "int", "delim", "accent", "rel", "alpha", "bold",
    "ams", "op", "greek",
];

const LETTERS: &[&str] = &[
    "x", "y", "z", "a", "b", "n", "k", "f(x)", "g", "t", "i", "j",
];
const GREEK: &[&str] = &[
    "\\alpha",
    "\\beta",
    "\\gamma",
    "\\delta",
    "\\epsilon",
    "\\theta",
    "\\lambda",
    "\\mu",
    "\\pi",
    "\\sigma",
    "\\phi",
    "\\omega",
    "\\Gamma",
    "\\Delta",
    "\\Omega",
    "\\varepsilon",
    "\\varphi",
];
const BINS: &[&str] = &["+", "-", "\\cdot", "\\times", "\\pm", "\\circ", "\\oplus"];
const RELS: &[&str] = &[
    "=",
    "<",
    ">",
    "\\leq",
    "\\geq",
    "\\neq",
    "\\approx",
    "\\sim",
    "\\equiv",
    "\\in",
    "\\subseteq",
    "\\to",
    "\\mapsto",
    "\\Rightarrow",
    "\\propto",
];

fn atom(r: &mut Rng) -> String {
    if r.chance(0.3) {
        (*r.pick(GREEK)).to_string()
    } else if r.chance(0.15) {
        r.range(1, 99).to_string()
    } else {
        (*r.pick(LETTERS)).to_string()
    }
}

/// A random formula of `kind` (`display`: larger constructs).
fn formula(r: &mut Rng, kind: &str, display: bool) -> String {
    let a = atom(r);
    let b = atom(r);
    let c = atom(r);
    let bin = *r.pick(BINS);
    let rel = *r.pick(RELS);
    let core = match kind {
        "script" => format!("{a}^{{{b}}}_{{{c}}} {bin} {b}_{{i}}^2"),
        "frac" => format!("\\frac{{{a} {bin} {b}}}{{{c}}} {rel} \\tfrac{{1}}{{2}}"),
        "sqrt" => format!("\\sqrt{{{a}^2 {bin} {b}}} {rel} \\sqrt[3]{{{c}}}"),
        "sum" => format!("\\sum_{{i=1}}^{{n}} {a}_i {rel} \\prod_{{k}} {b}_k"),
        "int" => format!("\\int_0^{{1}} {a}\\,d{b} {rel} \\oint {c}"),
        "delim" => format!(
            "\\left( {a} {bin} \\frac{{{b}}}{{{c}}} \\right) {rel} \\bigl[ {a} \\bigr] {bin} \\|{b}\\|"
        ),
        "accent" => format!("\\hat{{{a}}} {bin} \\bar{{{b}}} {rel} \\tilde{{{c}}} {bin} \\vec{{v}} {bin} \\widehat{{xy}}"),
        "rel" => format!("{a} {rel} {b} {} {c}", r.pick(RELS)),
        "alpha" => format!("\\mathcal{{L}}({a}) {rel} \\mathbb{{E}}[{b}] {bin} \\mathrm{{d}}{c}"),
        "bold" => format!("\\mathbf{{{}}} {bin} \\boldsymbol{{{a}}}", r.pick(&["x", "A", "W"])),
        "ams" => format!("{a} \\leqslant {b} \\lesssim {c} {bin} \\mathfrak{{g}}"),
        "op" => format!("\\log {a} {bin} \\max_{{i}} {b} {bin} \\exp({c}) {rel} \\lim_{{n\\to\\infty}} {a}_n"),
        "greek" => format!("{} {bin} {} {rel} {}", r.pick(GREEK), r.pick(GREEK), r.pick(GREEK)),
        _ => format!("{a} {bin} {b} {rel} {c}"),
    };
    if display && r.chance(0.5) {
        format!(
            "{core} {} \\frac{{\\partial {a}}}{{\\partial {b}}}",
            r.pick(BINS)
        )
    } else {
        core
    }
}

/// The math generator: paragraphs of text with inline formulas (each followed by a
/// marker `M<kind><n>q`, so its x position measures the formula's width), and
/// displays between markers, under one of [`MATH_SETUPS`] at one of its class sizes,
/// justified (line breaks) or ragged right (x positions without glue setting).
pub fn math(seed: u64) -> Doc {
    let r = &mut Rng::new(seed);
    let ids = &mut Ids::default();
    let &(name, pre, sizes) = r.pick(MATH_SETUPS);
    let size = *r.pick(sizes);
    let ragged = r.chance(0.5);
    let mut tex = format!("% difftest area=math seed={seed} setup={name}-{size} cols=1\n");
    let _ = writeln!(tex, "\\documentclass[{size}pt]{{article}}");
    tex.push_str(pre);
    tex.push('\n');
    tex.push_str("\\raggedbottom\n");
    tex.push_str("\\begin{document}\n");
    if ragged {
        tex.push_str("\\raggedright\n");
    }
    let mut body = Vec::new();
    for _ in 0..r.range(5, 9) {
        let mut p = format!("{} {}", ids.m("P"), words(r, 3, 8));
        for _ in 0..r.range(2, 6) {
            let kind = *r.pick(MATH_KINDS);
            let f = formula(r, kind, false);
            let _ = write!(
                p,
                " ${f}$ {} {}",
                ids.m(&format!("M{kind}")),
                words(r, 2, 9)
            );
        }
        if r.chance(0.4) {
            let kind = *r.pick(MATH_KINDS);
            let f = formula(r, kind, true);
            let env = if r.chance(0.5) {
                "equation"
            } else {
                "equation*"
            };
            let _ = write!(
                p,
                " {}\n\\begin{{{env}}}\n{f}\n\\end{{{env}}}\n{} {}",
                ids.m("B"),
                ids.m("A"),
                words(r, 3, 10)
            );
        }
        let _ = write!(p, " {}.", ids.m("Z"));
        body.push(p);
    }
    tex.push_str(&body.join("\n\n"));
    tex.push_str("\n\\end{document}\n");
    Doc {
        area: "math",
        seed,
        tex,
    }
}

/// The generator of `area`.
pub fn generator(area: &str) -> Option<Generator> {
    AREAS.iter().find(|a| a.0 == area).map(|a| a.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC §9.2: the differential documents are reproducible from their seed.
    #[test]
    fn generators_are_deterministic_and_marked() {
        for (area, g, _) in AREAS {
            for seed in 0..20 {
                let a = g(seed);
                assert_eq!(a.tex, g(seed).tex, "{area} {seed}");
                assert!(a
                    .tex
                    .starts_with(&format!("% difftest area={area} seed={seed}")));
                assert!(a.tex.contains("\\begin{document}"));
                assert!(
                    *area == "paragraphs" || a.tex.contains("1q"),
                    "{area} {seed}: no marker"
                );
                let body = a.tex.split("\\begin{document}").nth(1).unwrap_or_default();
                for b in body.split("\n\n") {
                    assert!(!b.trim().is_empty(), "{area} {seed}: empty block");
                }
            }
        }
    }

    #[test]
    fn rng_is_stable() {
        let mut r = Rng::new(1);
        let v: Vec<usize> = (0..5).map(|_| r.below(100)).collect();
        let mut r2 = Rng::new(1);
        let v2: Vec<usize> = (0..5).map(|_| r2.below(100)).collect();
        assert_eq!(v, v2);
        assert!(Rng::new(2).next() != Rng::new(1).next());
    }
}
