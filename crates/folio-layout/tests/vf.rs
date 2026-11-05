//! Virtual fonts (SPEC §6.4): the VF parser never panics, and real PSNFSS VFs load.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use folio_layout::vf::{parse_vf, VfOp};
use folio_layout::{FileKind, FileResolver, FontSize, FontStore, KpseResolver, Scaled};
use proptest::prelude::*;
use std::sync::OnceLock;

fn ptmr8t_vf() -> Option<&'static Vec<u8>> {
    static B: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    B.get_or_init(|| {
        let kpse = KpseResolver::new("pdflatex");
        let p = kpse.find("ptmr8t.vf", FileKind::Vf)?;
        std::fs::read(p).ok()
    })
    .as_ref()
}

// SPEC §6.4: T1 Times is a virtual font over the 8r-encoded `ptmr8r`.
#[test]
fn s6_4_ptmr8t_is_virtual_over_ptmr8r() {
    let kpse = KpseResolver::new("pdflatex");
    if kpse.find("ptmr8t.tfm", FileKind::Tfm).is_none() {
        folio_testkit::skip("ptmr8t.tfm (PSNFSS Times)");
        return;
    }
    let mut fonts = FontStore::new();
    let id = fonts
        .load(&kpse, "ptmr8t", FontSize::At(Scaled::pt(10)))
        .expect("ptmr8t loads");
    let f = fonts.get(id);
    let vf = f.vf.as_deref().expect("ptmr8t is virtual");
    let base = fonts.get(vf.fonts[0]);
    assert_eq!(base.name, "ptmr8r");
    assert_eq!(base.size, Scaled::pt(10));
    assert!(base.vf.is_none());
    // 'A' is a plain set_char in ptmr8r
    let ops = vf.packet(u16::from(b'A')).expect("packet for A");
    assert!(ops
        .iter()
        .any(|o| matches!(o, VfOp::Char { ch, advance: true, .. } if *ch == u16::from(b'A'))));
    assert!(fonts.vf_warnings().is_empty());
    // OT1 Times too
    let id = fonts
        .load(&kpse, "ptmr7t", FontSize::At(Scaled::pt(10)))
        .expect("ptmr7t loads");
    assert!(fonts.get(id).vf.is_some());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    // SPEC §6.4: arbitrary bytes never panic the VF parser.
    #[test]
    fn s6_4_vf_parser_total_on_random_bytes(data in proptest::collection::vec(any::<u8>(), 0..512)) {
        let _ = parse_vf(&data);
        let mut d = vec![247u8, 202];
        d.extend_from_slice(&data);
        if let Ok(raw) = parse_vf(&d) {
            let _ = raw.font_sizes(Scaled::pt(10));
            let _ = raw.scale(Scaled::pt(10), Vec::new());
        }
    }

    // SPEC §6.4: a corrupted or truncated real VF is an error or a valid font, never a panic.
    #[test]
    fn s6_4_vf_parser_total_on_corrupted_vf(
        flips in proptest::collection::vec((any::<usize>(), any::<u8>()), 0..16),
        cut in any::<usize>(),
    ) {
        let Some(orig) = ptmr8t_vf() else { return Ok(()); };
        let mut d = orig.clone();
        for (i, b) in flips {
            let n = d.len();
            d[i % n] = b;
        }
        let keep = if cut % 3 == 0 { cut % (d.len() + 1) } else { d.len() };
        d.truncate(keep);
        if let Ok(raw) = parse_vf(&d) {
            let _ = raw.font_sizes(Scaled::pt(10));
            let _ = raw.scale(Scaled::pt(10), Vec::new());
        }
    }
}
