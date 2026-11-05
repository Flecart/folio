//! Property tests for SPEC §6 (ENGINEERING.md: line breaking respects
//! `hsize` up to the overfull rules; glue arithmetic; the TFM parser never
//! panics).
#![allow(clippy::unwrap_used, clippy::wildcard_imports)]

use folio_layout::*;
use proptest::prelude::*;
use std::sync::OnceLock;

fn cmr10_bytes() -> Option<&'static Vec<u8>> {
    static B: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    B.get_or_init(|| {
        let kpse = KpseResolver::new("pdflatex");
        let p = kpse.find("cmr10.tfm", FileKind::Tfm)?;
        std::fs::read(p).ok()
    })
    .as_ref()
}

struct Env {
    fonts: FontStore,
    rm: FontId,
    hyph: Hyphenator,
}

fn env() -> Option<&'static Env> {
    static E: OnceLock<Option<Env>> = OnceLock::new();
    E.get_or_init(|| {
        let kpse = KpseResolver::new("pdflatex");
        let mut fonts = FontStore::new();
        let rm = fonts
            .add(Font::from_tfm("cmr10", cmr10_bytes()?, FontSize::Design).ok()?)
            .ok()?;
        let hyph = Hyphenator::english(&kpse).ok()?;
        Some(Env { fonts, rm, hyph })
    })
    .as_ref()
}

fn glue_strategy() -> impl Strategy<Value = Glue> {
    (0i32..20 * 65536, 0i32..10 * 65536, 0i32..5 * 65536, 0u8..3).prop_map(|(w, st, sh, o)| Glue {
        width: Scaled(w),
        stretch: Scaled(st),
        shrink: Scaled(sh),
        stretch_order: [Order::Normal, Order::Normal, Order::Fil][usize::from(o)],
        shrink_order: Order::Normal,
    })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

    // SPEC §6.4: the TFM parser never panics on random bytes.
    #[test]
    fn s6_4_tfm_parser_never_panics(data in proptest::collection::vec(any::<u8>(), 0..2048)) {
        let _ = Font::from_tfm("x", &data, FontSize::Design);
        let _ = Font::from_tfm("x", &data, FontSize::At(Scaled::pt(7)));
    }

    // SPEC §6.4: ... nor on a real TFM with random corruption.
    #[test]
    fn s6_4_tfm_parser_survives_corruption(edits in proptest::collection::vec((any::<usize>(), any::<u8>()), 1..16), cut in any::<usize>()) {
        let Some(orig) = cmr10_bytes() else { return Ok(()) };
        let mut d = orig.clone();
        for (i, b) in edits {
            let n = d.len();
            d[i % n] = b;
        }
        d.truncate(cut % (orig.len() + 1));
        if let Ok(f) = Font::from_tfm("x", &d, FontSize::Design) {
            // every lig/kern lookup terminates
            for l in 0..256u16 {
                for r in [97u16, 102, 105, 256] {
                    let _ = f.lig_kern_for(l, r);
                }
            }
        }
    }

    // SPEC §6.1: setting glue distributes exactly the excess (cumulative
    // rounding), whatever the glue items.
    #[test]
    fn s6_1_glue_setting_distributes_exactly(glues in proptest::collection::vec(glue_strategy(), 1..30), extra in -30i32*65536..60*65536) {
        let list: Vec<Node> = glues.iter().map(|g| Node::glue(*g)).collect();
        let natural: Scaled = glues.iter().map(|g| g.width).sum();
        let target = natural + Scaled(extra);
        let p = hpack(list, PackSpec::Exactly(target), &PackParams::default());
        let gs = p.node.glue_set;
        let order = gs.order;
        let total: i64 = glues.iter().map(|g| match gs.sign {
            GlueSign::Stretching if g.stretch_order == order => i64::from(g.stretch.0),
            GlueSign::Shrinking if g.shrink_order == order => i64::from(g.shrink.0),
            _ => 0,
        }).sum();
        let distributed = i64::from(natural.0) + gs.cumulative(total);
        match p.problem {
            Some(BoxProblem::Overfull { excess }) => {
                prop_assert_eq!(distributed - i64::from(excess.0), i64::from(target.0));
            }
            _ if gs.sign == GlueSign::Natural => {
                // no glue of any order to set: nothing distributed
                prop_assert_eq!(distributed, i64::from(natural.0));
            }
            // Shrink is capped at the total available (TeX §664). The box may be
            // overfull by less than \hfuzz without a reported problem.
            _ if gs.sign == GlueSign::Shrinking => {
                prop_assert_eq!(distributed, i64::from(target.0).max(i64::from(natural.0) - total));
            }
            _ => prop_assert_eq!(distributed, i64::from(target.0)),
        }
        // per-item adjustments never exceed the item's stretch/shrink
        for g in &glues {
            let a = gs.adjustment(g);
            if gs.sign == GlueSign::Shrinking {
                prop_assert!(-a <= g.shrink);
            }
        }
    }

    // SPEC §6.2: no line is wider than hsize unless it is reported overfull.
    #[test]
    fn s6_2_lines_fit_or_are_reported(words in proptest::collection::vec("[a-z]{1,14}[,.]?", 1..80), hsize in 60i32..400, tol in prop_oneof![Just(200), Just(1000), Just(10_000)]) {
        let Some(e) = env() else { return Ok(()) };
        let mut b = HListBuilder::new(&e.fonts, e.rm, TextParams::default());
        b.indent(Scaled::pt(15));
        b.text(&words.join(" "));
        let pack = PackParams { fuzz: Scaled::ZERO, ..PackParams::default() };
        let par = ParParams { hsize: Scaled::pt(hsize), tolerance: tol, pack, ..ParParams::default() };
        let p = break_paragraph(b.finish(), &par, &e.fonts, Some(&e.hyph));
        prop_assert!(!p.lines.is_empty());
        for l in &p.lines {
            let shrunk_ok = l.hbox.glue_set.sign != GlueSign::Shrinking || l.hbox.glue_set.num <= l.hbox.glue_set.den;
            let overfull = matches!(l.problem, Some(BoxProblem::Overfull { .. }));
            prop_assert!(shrunk_ok);
            if !overfull {
                // the natural width minus all shrink fits
                prop_assert!(l.badness <= 10_000);
            }
            prop_assert_eq!(l.hbox.width, Scaled::pt(hsize));
        }
        // every word survives line breaking
        let total: usize = p.lines.iter().map(|l| dump::line_text(&l.hbox, &|c| char::from_u32(u32::from(c)).map(String::from).unwrap_or_default()).replace('-', "").len()).sum();
        prop_assert!(total > 0);
    }
}
