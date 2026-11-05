//! Spec tests for SPEC §6 that use the installed TeX fonts and patterns.
//! They are skipped (with a message) when kpse cannot find the files.
#![allow(clippy::unwrap_used, clippy::wildcard_imports)]

use folio_layout::dump::{dump_box, dump_list, line_text};
use folio_layout::*;
use std::sync::OnceLock;

struct Env {
    fonts: FontStore,
    rm: FontId,
    hyph: Hyphenator,
}

fn env() -> Option<&'static Env> {
    static ENV: OnceLock<Option<Env>> = OnceLock::new();
    ENV.get_or_init(|| {
        let kpse = KpseResolver::new("pdflatex");
        let mut fonts = FontStore::new();
        let rm = fonts.load(&kpse, "cmr10", FontSize::Design).ok()?;
        let hyph = Hyphenator::english(&kpse).ok()?;
        Some(Env { fonts, rm, hyph })
    })
    .as_ref()
    .or_else(|| {
        folio_testkit::skip("cmr10.tfm or hyphen.tex");
        None
    })
}

fn text(e: &Env, s: &str, indent: bool) -> NodeList {
    let mut b = HListBuilder::new(&e.fonts, e.rm, TextParams::default());
    if indent {
        b.indent(Scaled::pt(15));
    }
    b.text(s);
    b.finish()
}

fn ot1(c: u16) -> String {
    match c {
        11 => "ff".into(),
        12 => "fi".into(),
        13 => "fl".into(),
        14 => "ffi".into(),
        15 => "ffl".into(),
        c => char::from_u32(u32::from(c))
            .map(String::from)
            .unwrap_or_default(),
    }
}

const PARA: &str = "However little known the feelings or views of \
such a man may be on his first entering a neighbourhood, this truth is so well fixed in the \
minds of the surrounding families, that he is considered the rightful property of some one or \
other of their daughters.";

// SPEC §6.4: TFM metrics scaled with TeX's store_scaled.
#[test]
fn s6_4_cmr10_metrics() {
    let Some(e) = env() else { return };
    let f = e.fonts.get(e.rm);
    assert_eq!(f.design_size, Scaled::pt(10));
    assert_eq!(f.space().to_string(), "3.33333");
    assert_eq!(f.space_stretch().to_string(), "1.66666");
    assert_eq!(f.space_shrink().to_string(), "1.11111");
    assert_eq!(f.x_height().to_string(), "4.30554");
    assert_eq!(f.quad().to_string(), "10.00002");
    assert_eq!(f.extra_space().to_string(), "1.11111");
    assert_eq!(
        f.char(u16::from(b'a')).unwrap().width.to_string(),
        "5.00002"
    );
    // ligature f + i -> char 12, kern A V
    let fi = f.lig_kern_for(u16::from(b'f'), u16::from(b'i')).unwrap();
    assert!(fi.op < 128);
    assert_eq!(fi.rem, 12);
    assert_eq!(
        f.kern_between(u16::from(b'A'), u16::from(b'V'))
            .unwrap()
            .to_string(),
        "-1.11113"
    );
}

// SPEC §6.4: scaling to a different size.
#[test]
fn s6_4_at_size_scaling() {
    let kpse = KpseResolver::new("pdflatex");
    let mut fonts = FontStore::new();
    let Ok(id) = fonts.load(&kpse, "cmbx12", FontSize::At(Scaled::from_decimal(14, "4"))) else {
        folio_testkit::skip("cmbx12.tfm");
        return;
    };
    let f = fonts.get(id);
    assert_eq!(f.size.to_string(), "14.4");
    assert_eq!(f.quad().to_string(), "16.19998");
}

// SPEC §6.1: text becomes glyphs, ligatures, kerns and interword glue.
#[test]
fn s6_1_text_builder_ligatures_and_kerns() {
    let Some(e) = env() else { return };
    let list = text(e, "``AVoid office fluff.''", false);
    insta::assert_snapshot!(dump_list(&list, &e.fonts));
}

// SPEC §6.1: space factor (\sfcode) scales interword glue.
#[test]
fn s6_1_space_factor_after_sentence() {
    let Some(e) = env() else { return };
    let list = text(e, "end. Next) I. Then, x", false);
    let glues: Vec<String> = list
        .iter()
        .filter_map(|n| {
            if let Node::Glue(g) = n {
                Some(g.spec.to_string())
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        glues,
        [
            "4.44444 plus 4.99997pt minus 0.37036pt", // after '.' (3000)
            "3.33333 plus 1.66666pt minus 1.11111pt", // after ')' (sf code 0 keeps 1000)
            "3.33333 plus 1.66666pt minus 1.11111pt", // after 'I.' (999 then 3000 -> 1000)
            "3.33333 plus 2.08331pt minus 0.88889pt", // after ',' (1250)
        ]
    );
    // \frenchspacing
    let tp = TextParams {
        sfcodes: SfCodes::latex().french(),
        ..TextParams::default()
    };
    let mut b = HListBuilder::new(&e.fonts, e.rm, tp);
    b.text("end. x");
    let l = b.finish();
    assert!(l
        .iter()
        .any(|n| matches!(n, Node::Glue(g) if g.spec.width == e.fonts.get(e.rm).space())));
}

// SPEC §6.2: hyphenation with the real TeX patterns (hyphen.tex).
#[test]
fn s6_2_hyphen_tex_patterns() {
    let Some(e) = env() else { return };
    let p = e.hyph.language(0).unwrap();
    assert!(p.len() > 4000);
    assert_eq!(p.exception_count(), 14);
    assert_eq!(p.show("hyphenation", 2, 3), "hy-phen-ation");
    assert_eq!(p.show("difficult", 2, 3), "dif-fi-cult");
    assert_eq!(p.show("table", 2, 3), "ta-ble");
    assert_eq!(p.show("transcendental", 2, 3), "tran-scen-den-tal");
    assert_eq!(p.show("present", 2, 3), "present");
}

// SPEC §6.2: hyphenated words are reconstituted with their ligatures
// (TeX §903–§918): "difficult" gets \discretionary{f-}{fi}{ffi}.
#[test]
fn s6_2_reconstitution_of_difficult() {
    let Some(e) = env() else { return };
    // force hyphenation: a very narrow line and no first pass
    let par = ParParams {
        hsize: Scaled::pt(20),
        pretolerance: -1,
        tolerance: 10_000,
        ..ParParams::default()
    };
    let list = text(e, "difficult difficult", false);
    let para = break_paragraph(list, &par, &e.fonts, Some(&e.hyph));
    let lines: Vec<String> = para
        .lines
        .iter()
        .map(|l| line_text(&l.hbox, &ot1))
        .collect();
    insta::assert_snapshot!(lines.join("\n"));
}

// SPEC §6.2: Knuth-Plass breaks; box dumps of a small paragraph.
#[test]
fn s6_2_small_paragraph_box_dump() {
    let Some(e) = env() else { return };
    let par = ParParams {
        hsize: Scaled::pt(150),
        ..ParParams::default()
    };
    let para = break_paragraph(text(e, "We can deduce that, indeed, the objects in space and time can not take account of the Transcendental Deduction.", true), &par, &e.fonts, Some(&e.hyph));
    let mut s = format!("pass {} demerits {}\n", para.pass, para.demerits);
    for l in &para.lines {
        s.push_str(&dump_box(&l.hbox, true, &e.fonts));
    }
    insta::assert_snapshot!(s);
}

// SPEC §6.2: the article parameters break the opening of Pride and
// Prejudice exactly as pdflatex does.
#[test]
fn s6_2_matches_pdflatex_breaks() {
    let Some(e) = env() else { return };
    let par = ParParams::latex_article_10pt();
    let para = break_paragraph(text(e, PARA, true), &par, &e.fonts, Some(&e.hyph));
    let lines: Vec<String> = para
        .lines
        .iter()
        .map(|l| line_text(&l.hbox, &ot1))
        .collect();
    assert_eq!(
        lines,
        [
            // verified against pdflatex (examples/demo.rs, block 2)
            "However little known the feelings or views of such a man may be on his",
            "first entering a neighbourhood, this truth is so well fixed in the minds of the",
            "surrounding families, that he is considered the rightful property of some one or",
            "other of their daughters.",
        ]
    );
    assert_eq!(para.pass, 1);
}

// SPEC §6.2: \looseness=1 makes the paragraph one line longer if possible.
#[test]
fn s6_2_looseness() {
    let Some(e) = env() else { return };
    let tight = break_paragraph(
        text(e, PARA, true),
        &ParParams::default(),
        &e.fonts,
        Some(&e.hyph),
    );
    let par = ParParams {
        looseness: 1,
        tolerance: 10_000,
        ..ParParams::default()
    };
    let loose = break_paragraph(text(e, PARA, true), &par, &e.fonts, Some(&e.hyph));
    assert_eq!(loose.len(), tight.len() + 1);
    let par = ParParams {
        looseness: -1,
        tolerance: 10_000,
        ..ParParams::default()
    };
    let short = break_paragraph(text(e, PARA, true), &par, &e.fonts, Some(&e.hyph));
    assert!(short.len() <= tight.len());
}

// SPEC §6.2: \emergencystretch rescues a paragraph that is otherwise overfull.
#[test]
fn s6_2_emergency_stretch() {
    let Some(e) = env() else { return };
    let words = "Antidisestablishmentarianism notwithstanding, incomprehensibilities proliferate.";
    let par = ParParams {
        hsize: Scaled::pt(120),
        ..ParParams::default()
    };
    let p1 = break_paragraph(text(e, words, false), &par, &e.fonts, None);
    assert!(p1
        .lines
        .iter()
        .any(|l| matches!(l.problem, Some(BoxProblem::Overfull { .. }))));
    assert_eq!(p1.pass, 2);
    let par = ParParams {
        emergency_stretch: Scaled::pt(200),
        ..par
    };
    let p2 = break_paragraph(text(e, words, false), &par, &e.fonts, None);
    assert_eq!(p2.pass, 3);
}

// SPEC §6.2: \parshape and \hangindent set line widths and indents.
#[test]
fn s6_2_parshape_and_hangindent() {
    let Some(e) = env() else { return };
    let par = ParParams {
        hang_indent: Scaled::pt(30),
        hang_after: -2,
        ..ParParams::default()
    };
    let p = break_paragraph(text(e, PARA, false), &par, &e.fonts, Some(&e.hyph));
    assert_eq!(p.lines[0].hbox.shift, Scaled::pt(30));
    assert_eq!(p.lines[0].hbox.width, Scaled::pt(315));
    assert_eq!(p.lines[2].hbox.shift, Scaled::ZERO);
    let par = ParParams {
        par_shape: vec![
            (Scaled::pt(10), Scaled::pt(200)),
            (Scaled::ZERO, Scaled::pt(300)),
        ],
        ..ParParams::default()
    };
    let p = break_paragraph(text(e, PARA, false), &par, &e.fonts, Some(&e.hyph));
    assert_eq!(
        (p.lines[0].hbox.shift, p.lines[0].hbox.width),
        (Scaled::pt(10), Scaled::pt(200))
    );
    assert!(p.lines[1..].iter().all(|l| l.hbox.width == Scaled::pt(300)));
}

// SPEC §6.2: post_line_break inserts club/widow/broken penalties and
// interline glue.
#[test]
fn s6_2_interline_glue_and_penalties() {
    let Some(e) = env() else { return };
    let par = ParParams::default();
    let p = break_paragraph(text(e, PARA, true), &par, &e.fonts, Some(&e.hyph));
    let pens: Vec<i32> = p.lines.iter().map(|l| l.penalty_after).collect();
    assert_eq!(pens, [150, 0, 150, 0]);
    let mut v = VListBuilder::new();
    v.append_paragraph(p, &par);
    let list = v.finish();
    let glue = list
        .iter()
        .find_map(|n| if let Node::Glue(g) = n { Some(g) } else { None })
        .unwrap();
    assert_eq!(glue.kind, GlueKind::BaselineSkip);
}

// SPEC §6.3: pages are broken with the page-cost formula; \topskip.
#[test]
fn s6_3_page_builder_fills_pages() {
    let Some(e) = env() else { return };
    let par = ParParams::default();
    let mut v = VListBuilder::new();
    for _ in 0..20 {
        v.push(Node::glue_kind(
            Glue::new(Scaled::ZERO, Scaled::pt(1), Scaled::ZERO),
            GlueKind::ParSkip,
        ));
        let p = break_paragraph(text(e, PARA, true), &par, &e.fonts, Some(&e.hyph));
        v.append_paragraph(p, &par);
    }
    let pages = build_pages(v.finish(), &PageParams::latex_article_10pt());
    // 80 lines, 46 lines per page (topskip 10pt + 45 x 12pt = 550pt)
    assert_eq!(pages.len(), 2);
    let first = &pages[0].body;
    assert!(
        matches!(&first.list[0], Node::Glue(g) if g.kind == GlueKind::TopSkip && g.spec.width == Scaled::from_decimal(3, "05556"))
    );
    let lines0 = first
        .list
        .iter()
        .filter(|n| matches!(n, Node::HList(_)))
        .count();
    assert!((44..=46).contains(&lines0), "{lines0} lines on page 1");
    assert_eq!(first.height, Scaled::pt(550));
}

// SPEC §6.3 item 3: footnotes are insertions with \skip\footins.
#[test]
fn s6_3_footnote_insert_reduces_goal() {
    let Some(e) = env() else { return };
    let par = ParParams::default();
    let line = |s: &str| {
        let p = break_paragraph(text(e, s, false), &par, &e.fonts, None);
        p.lines.into_iter().next().unwrap().hbox
    };
    let mut v = VListBuilder::new();
    let fnote = make_insert(
        FOOTINS,
        vec![line("A footnote.").into_hlist()],
        Glue::ZERO,
        Scaled::pt(4),
        20_000,
    );
    for i in 0..60 {
        v.append_box(
            line("Some text"),
            par.baseline_skip,
            par.line_skip,
            par.line_skip_limit,
        );
        if i == 3 {
            v.push(fnote.clone());
        }
    }
    let pages = build_pages(v.finish(), &PageParams::latex_article_10pt());
    assert!(pages[0].inserts.contains_key(&FOOTINS));
    let n0 = pages[0]
        .body
        .list
        .iter()
        .filter(|n| matches!(n, Node::HList(_)))
        .count();
    // 9pt skip plus the footnote's height cost one line
    assert_eq!(n0, 44);
    let composed = compose_page(pages[0].clone(), &PageLayout::default(), vec![], vec![]);
    assert!(composed.content.height + composed.content.depth > Scaled::pt(600));
}

// SPEC §6.3: vert_break picks the best break for a height.
#[test]
fn s6_3_vert_break() {
    let b = |h: i32| {
        BoxNode {
            height: Scaled::pt(h),
            ..BoxNode::default()
        }
        .into_vlist()
    };
    let list = vec![
        b(10),
        Node::glue(Glue::new(Scaled::pt(2), Scaled::pt(1), Scaled::ZERO)),
        b(10),
        Node::Penalty(-50),
        b(10),
    ];
    let (q, hd) = page::vert_break(&list, Scaled::pt(23), Scaled::pt(2));
    assert_eq!(q, Some(3));
    assert_eq!(hd, Scaled::pt(22));
}
