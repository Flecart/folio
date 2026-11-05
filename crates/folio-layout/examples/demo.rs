//! End-to-end demo without the parser (P2): typesets the first chapter of
//! *Pride and Prejudice* and the 164 paragraphs of `kantlipsum` in cmr10 at
//! 10pt with LaTeX `article` parameters, breaks lines and pages, and writes
//! a PDF. It also writes an equivalent LaTeX source, so pdflatex can be
//! used as the oracle, and compares the line breaks of both PDFs.
//!
//! ```text
//! cargo run --release -p folio-layout --example demo -- OUTDIR
//! cd OUTDIR && pdflatex demo-oracle.tex
//! cargo run --release -p folio-layout --example demo -- OUTDIR --compare OUTDIR/demo-oracle.pdf
//! ```
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_precision_loss
)]

use folio_layout::{
    break_paragraph, compose_page, hpack, Font, FontId, FontSize, FontStore, Glue, GlueKind,
    HListBuilder, Hyphenator, Kern, KernKind, KpseResolver, Node, PackParams, PackSpec,
    PageBuilder, PageLayout, PageParams, ParParams, Scaled, TextParams, VListBuilder,
};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const PRIDE: &str = include_str!("data/pride-and-prejudice-ch1.txt");

enum Block {
    Section(String),
    Para(String),
}

fn kant_paragraphs(kpse: &KpseResolver) -> Vec<String> {
    use folio_layout::FileResolver;
    let Some(p) = kpse.find("kantlipsum.sty", folio_layout::FileKind::Tex) else {
        eprintln!("kantlipsum.sty not found; using Pride and Prejudice only");
        return Vec::new();
    };
    let s = std::fs::read_to_string(p).unwrap();
    let mut out = Vec::new();
    let mut rest = s.as_str();
    while let Some(i) = rest.find("\\__kgl_newpara:n {") {
        rest = &rest[i + "\\__kgl_newpara:n {".len()..];
        let end = rest.find('}').unwrap();
        out.push(rest[..end].split_whitespace().collect::<Vec<_>>().join(" "));
        rest = &rest[end..];
    }
    out
}

fn blocks(kpse: &KpseResolver) -> Vec<Block> {
    let mut b = vec![Block::Section("Pride and Prejudice, Chapter 1".into())];
    for p in PRIDE.split("\n\n") {
        let p = p.split_whitespace().collect::<Vec<_>>().join(" ");
        if !p.is_empty() {
            b.push(Block::Para(p));
        }
    }
    for (i, p) in kant_paragraphs(kpse).into_iter().enumerate() {
        if i % 41 == 0 {
            b.push(Block::Section(format!(
                "Kantian Prose, Part {}",
                i / 41 + 1
            )));
        }
        b.push(Block::Para(p));
    }
    b
}

/// `n.digits ex` with TeX's arithmetic (§455).
fn ex(font: &Font, int: i32, digits: &str) -> Scaled {
    let x = font.x_height();
    let f = folio_layout::scaled::round_decimals(digits);
    Scaled(x.0 * int + x.xn_over_d(f, 65536).0)
}

fn ot1_text(c: u16) -> String {
    match c {
        11 => "ff".into(),
        12 => "fi".into(),
        13 => "fl".into(),
        14 => "ffi".into(),
        15 => "ffl".into(),
        92 | 34 => "\"".into(),
        96 | 39 => "'".into(),
        123 => "-".into(),
        124 => "--".into(),
        c => char::from_u32(u32::from(c))
            .map(String::from)
            .unwrap_or_default(),
    }
}

struct Doc {
    fonts: FontStore,
    rm: FontId,
    it: FontId,

    hyph: Hyphenator,
    par: ParParams,
}

impl Doc {
    /// Builds the hlist of a paragraph written with `\emph{...}` markup.
    fn hlist(&self, text: &str, indent: bool) -> Vec<Node> {
        let mut b = HListBuilder::new(&self.fonts, self.rm, TextParams::default());
        if indent {
            b.indent(Scaled::pt(15));
        }
        let chars: Vec<char> = text.chars().collect();
        let mut i = 0;
        let mut in_emph = false;
        let mut last_char = 0u16;
        while i < chars.len() {
            let c = chars[i];
            if chars[i..].starts_with(&['\\', 'e', 'm', 'p', 'h', '{']) {
                b.set_font(self.it);
                in_emph = true;
                i += 6;
                continue;
            }
            if c == '}' && in_emph {
                // \check@icr: italic correction unless followed by . or ,
                let next = chars.get(i + 1).copied();
                if !matches!(next, Some('.' | ',')) {
                    let ic = self
                        .fonts
                        .get(self.it)
                        .char(last_char)
                        .map_or(Scaled::ZERO, |m| m.italic);
                    if ic != Scaled::ZERO {
                        b.push(Node::Kern(Kern {
                            width: ic,
                            kind: KernKind::Explicit,
                        }));
                    }
                }
                b.set_font(self.rm);
                in_emph = false;
                i += 1;
                continue;
            }
            if c == ' ' {
                b.space();
            } else {
                last_char = c as u16;
                b.char(c as u16);
            }
            i += 1;
        }
        b.finish()
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let outdir = PathBuf::from(args.get(1).map_or(".", String::as_str));
    std::fs::create_dir_all(&outdir).unwrap();
    let hsize: i32 = args
        .iter()
        .position(|a| a == "--hsize")
        .and_then(|i| args.get(i + 1))
        .map_or(345, |v| v.parse().unwrap());
    let compare = args
        .iter()
        .position(|a| a == "--compare")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);

    let t0 = std::time::Instant::now();
    let kpse = KpseResolver::new("pdflatex");
    let mut fonts = FontStore::new();
    let rm = fonts.load(&kpse, "cmr10", FontSize::Design).unwrap();
    let it = fonts.load(&kpse, "cmti10", FontSize::Design).unwrap();
    let bf = fonts
        .load(&kpse, "cmbx12", FontSize::At(Scaled::from_decimal(14, "4")))
        .unwrap();
    let hyph = Hyphenator::english(&kpse).unwrap();
    let doc = Doc {
        fonts,
        rm,
        it,
        hyph,
        par: ParParams {
            hsize: Scaled::pt(hsize),
            ..ParParams::latex_article_10pt()
        },
    };
    let blocks = blocks(&kpse);
    let t_load = t0.elapsed();

    // ---- layout
    let t1 = std::time::Instant::now();
    let mut v = VListBuilder::new();
    let mut lines_dump: Vec<Vec<String>> = Vec::new();
    let mut after_heading = false;
    let mut section = 0;
    let rmf = doc.fonts.get(rm);
    let parskip = Glue::new(Scaled::ZERO, Scaled::pt(1), Scaled::ZERO);
    let mut passes = [0usize; 4];
    let mut overfull = 0;
    for blk in &blocks {
        match blk {
            Block::Section(title) => {
                section += 1;
                // \@startsection: \addpenalty\@secpenalty \addvspace{3.5ex plus 1ex minus .2ex}
                if !matches!(v.last(), Some(Node::Glue(_)) | None) {
                    v.push(Node::Penalty(-300));
                }
                v.push(Node::glue(Glue::new(
                    ex(rmf, 3, "5"),
                    ex(rmf, 1, ""),
                    ex(rmf, 0, "2"),
                )));
                v.push(Node::glue_kind(parskip, GlueKind::ParSkip));
                // heading: \noindent\hbox{1\quad} title, \Large\bfseries, \interlinepenalty\@M
                let bff = doc.fonts.get(bf);
                let mut hb = HListBuilder::new(&doc.fonts, bf, TextParams::default());
                hb.glue(Glue::ZERO);
                for c in section.to_string().chars() {
                    hb.char(c as u16);
                }
                hb.glue(Glue::fixed(bff.quad()));
                let numbox = hpack(hb.finish(), PackSpec::Natural, &PackParams::default()).node;
                let hang = numbox.width;
                let mut b = HListBuilder::new(&doc.fonts, bf, TextParams::default());
                b.push(numbox.into_hlist());
                b.text(title);
                let hp = ParParams {
                    hang_indent: hang,
                    inter_line_penalty: 10_000,
                    baseline_skip: Glue::fixed(Scaled::pt(18)),
                    ..doc.par.clone()
                };
                let para = break_paragraph(b.finish(), &hp, &doc.fonts, Some(&doc.hyph));
                lines_dump.push(
                    para.lines
                        .iter()
                        .map(|l| folio_layout::dump::line_text(&l.hbox, &ot1_text))
                        .collect(),
                );
                v.append_paragraph(para, &hp);
                v.push(Node::Penalty(10_000));
                v.push(Node::glue(Glue::new(
                    ex(rmf, 2, "3"),
                    ex(rmf, 0, "2"),
                    Scaled::ZERO,
                )));
                after_heading = true;
            }
            Block::Para(text) => {
                v.push(Node::glue_kind(parskip, GlueKind::ParSkip));
                let list = doc.hlist(text, !after_heading);
                let mut p = doc.par.clone();
                if after_heading {
                    p.club_penalty = 10_000;
                }
                after_heading = false;
                let para = break_paragraph(list, &p, &doc.fonts, Some(&doc.hyph));
                passes[usize::from(para.pass.min(3))] += 1;
                overfull += para
                    .lines
                    .iter()
                    .filter(|l| {
                        matches!(l.problem, Some(folio_layout::BoxProblem::Overfull { .. }))
                    })
                    .count();
                lines_dump.push(
                    para.lines
                        .iter()
                        .map(|l| folio_layout::dump::line_text(&l.hbox, &ot1_text))
                        .collect(),
                );
                v.append_paragraph(para, &p);
            }
        }
    }
    let t_break = t1.elapsed();
    let t2 = std::time::Instant::now();
    let mut pb = PageBuilder::new(PageParams::latex_article_10pt());
    pb.contribute(v.finish());
    let pages = pb.finish();
    let layout = PageLayout {
        text_width: Scaled::pt(hsize),
        ..PageLayout::latex_article_10pt()
    };
    let boxes: Vec<_> = pages
        .into_iter()
        .enumerate()
        .map(|(i, page)| {
            let mut fb = HListBuilder::new(&doc.fonts, rm, TextParams::default());
            fb.glue(Glue::fil());
            fb.text(&(i + 1).to_string());
            fb.glue(Glue::fil());
            compose_page(page, &layout, Vec::new(), fb.finish())
        })
        .collect();
    let t_pages = t2.elapsed();
    let t3 = std::time::Instant::now();
    let opts = folio_pdf::PdfOptions::from_env();
    let pdf = folio_pdf::write_pdf(
        &boxes,
        &doc.fonts,
        &folio_pdf::ImageStore::new(),
        &kpse,
        &opts,
    )
    .unwrap();
    let t_pdf = t3.elapsed();
    std::fs::write(outdir.join("demo.pdf"), &pdf).unwrap();

    // ---- lines dump and oracle source
    let mut dump = String::new();
    for (i, ls) in lines_dump.iter().enumerate() {
        let _ = writeln!(dump, "## block {i}");
        for l in ls {
            let _ = writeln!(dump, "{l}");
        }
    }
    std::fs::write(outdir.join("demo-lines.txt"), dump).unwrap();
    let mut tex = String::from(
        "\\documentclass{article}\n\\pdfpagewidth=\\paperwidth \\pdfpageheight=\\paperheight\n\\pdfcompresslevel=0\n",
    );
    let _ = writeln!(
        tex,
        "\\setlength\\textwidth{{{hsize}pt}}\n\\begin{{document}}"
    );
    for blk in &blocks {
        match blk {
            Block::Section(t) => {
                let _ = writeln!(tex, "\\section{{{t}}}\n");
            }
            Block::Para(p) => {
                let _ = writeln!(tex, "{p}\n");
            }
        }
    }
    tex.push_str("\\end{document}\n");
    std::fs::write(outdir.join("demo-oracle.tex"), tex).unwrap();
    let nlines: usize = lines_dump.iter().map(Vec::len).sum();
    println!(
        "blocks: {}, lines: {nlines}, pages: {}, passes: pre={} tol={} final={}, overfull lines: {overfull}",
        blocks.len(),
        boxes.len(),
        passes[1],
        passes[2],
        passes[3]
    );
    println!(
        "timings: load {:.1?}, line breaking {:.1?}, pages {:.1?}, pdf {:.1?} ({} bytes)",
        t_load,
        t_break,
        t_pages,
        t_pdf,
        pdf.len()
    );
    if let Some(oracle) = compare {
        compare_with(&lines_dump, &blocks, &oracle, &outdir.join("demo.pdf"));
    }
}

fn norm(s: &str) -> String {
    let s = s
        .replace('\u{FB00}', "ff")
        .replace('\u{FB01}', "fi")
        .replace('\u{FB02}', "fl")
        .replace('\u{FB03}', "ffi")
        .replace('\u{FB04}', "ffl")
        .replace(['\u{201C}', '\u{201D}'], "\"")
        .replace(['\u{2018}', '\u{2019}'], "'")
        .replace('\u{2013}', "-")
        .replace('\u{2014}', "--");
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn weight(s: &str) -> usize {
    s.chars()
        .filter(|c| !c.is_whitespace() && *c != '-' && !c.is_ascii_digit())
        .count()
}

fn pdftotext(pdf: &Path) -> Vec<String> {
    let out = std::process::Command::new("pdftotext")
        .arg("-nopgbrk")
        .arg("-layout")
        .arg(pdf)
        .arg("-")
        .output()
        .expect("pdftotext");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(norm)
        .filter(|l| !l.is_empty() && !l.chars().all(|c| c.is_ascii_digit()))
        .collect()
}

fn compare_with(mine: &[Vec<String>], blocks: &[Block], oracle: &Path, own_pdf: &Path) {
    let theirs = pdftotext(oracle);
    let ours_pdf = pdftotext(own_pdf);
    let mine_flat: Vec<String> = mine
        .iter()
        .flatten()
        .map(|l| norm(l))
        .filter(|l| !l.is_empty() && !l.chars().all(|c| c.is_ascii_digit()))
        .collect();
    println!(
        "own PDF text check: {} of {} lines extracted by pdftotext match the line dump",
        mine_flat
            .iter()
            .zip(&ours_pdf)
            .filter(|(a, b)| a == b)
            .count(),
        mine_flat.len()
    );
    let mut k = 0usize;
    let (mut same, mut total, mut paras) = (0usize, 0usize, 0usize);
    let mut diffs = String::new();
    for (bi, ls) in mine.iter().enumerate() {
        let target: usize = ls.iter().map(|l| weight(l)).sum();
        let mut acc = 0usize;
        let mut theirs_par = Vec::new();
        while acc < target && k < theirs.len() {
            acc += weight(&theirs[k]);
            theirs_par.push(theirs[k].clone());
            k += 1;
        }
        let ours: Vec<String> = ls.iter().map(|l| norm(l)).collect();
        if matches!(blocks[bi], Block::Para(_)) {
            paras += 1;
            total += ours.len();
            if ours == theirs_par {
                same += 1;
            } else {
                let _ = writeln!(
                    diffs,
                    "=== block {bi}: ours {} lines, pdflatex {} lines",
                    ours.len(),
                    theirs_par.len()
                );
                for i in 0..ours.len().max(theirs_par.len()) {
                    let a = ours.get(i).map_or("", String::as_str);
                    let b = theirs_par.get(i).map_or("", String::as_str);
                    let _ = writeln!(diffs, "{} {a}\n  {b}", if a == b { " " } else { "!" });
                }
            }
        }
    }
    std::fs::write(own_pdf.with_file_name("demo-diffs.txt"), diffs).unwrap();
    println!(
        "line-break agreement with pdflatex: {same}/{paras} paragraphs identical ({:.1}%), {total} lines",
        100.0 * same as f64 / paras.max(1) as f64
    );
}
