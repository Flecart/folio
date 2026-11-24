//! Spec tests for SPEC §6.4: virtual fonts are expanded at ship-out into their base
//! fonts, and bitmap fonts are embedded as Type 3. Skipped when the fonts are missing.
#![allow(clippy::unwrap_used, clippy::wildcard_imports)]

use folio_layout::*;
use folio_pdf::{write_pdf, ImageStore, PdfOptions};

fn one_page(fonts: &FontStore, f: FontId, text: &str) -> Vec<PageBox> {
    let par = ParParams::default();
    let mut v = VListBuilder::new();
    let mut b = HListBuilder::new(fonts, f, TextParams::default());
    b.text(text);
    v.append_paragraph(break_paragraph(b.finish(), &par, fonts, None), &par);
    build_pages(v.finish(), &PageParams::default())
        .into_iter()
        .map(|p| compose_page(p, &PageLayout::default(), vec![], vec![]))
        .collect()
}

fn find(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn uncompressed() -> PdfOptions {
    PdfOptions {
        compress_level: 0,
        object_streams: false,
        ..PdfOptions::default()
    }
}

// SPEC §6.4: T1 Times (ptmr8t, virtual) becomes the 8r-encoded NimbusRomNo9L-Regu.
#[test]
fn s6_4_virtual_font_embeds_base_font() {
    let kpse = KpseResolver::new("pdflatex");
    let mut fonts = FontStore::new();
    let Ok(f) = fonts.load(&kpse, "ptmr8t", FontSize::At(Scaled::pt(10))) else {
        folio_testkit::skip("ptmr8t.tfm (PSNFSS Times)");
        return;
    };
    let pdf = write_pdf(
        &one_page(&fonts, f, "Times office"),
        &fonts,
        &ImageStore::new(),
        &kpse,
        &uncompressed(),
    )
    .unwrap();
    assert!(find(&pdf, b"NimbusRomNo9L-Regu"));
    assert!(find(&pdf, b"/Differences"), "8r.enc re-encoding");
    assert!(find(&pdf, b"/Widths"));
    assert!(
        !find(&pdf, b"ptmr8t"),
        "the virtual font itself is not a PDF font"
    );
}

// SPEC §6.4: a font without a map entry (bbm10) is a Type 3 font from its PK file.
#[test]
fn s6_4_bitmap_font_is_type3() {
    let kpse = KpseResolver::new("pdflatex");
    let mut fonts = FontStore::new();
    let Ok(f) = fonts.load(&kpse, "bbm10", FontSize::At(Scaled::pt(10))) else {
        folio_testkit::skip("bbm10.tfm");
        return;
    };
    // keep: An existing PK file only: tests never run mktexpk (ADR-0005).
    if kpse.search().find_pk("bbm10", 600).is_none() {
        folio_testkit::skip("bbm10 600dpi PK file (run `mktexpk bbm10` once)");
        return;
    }
    let pdf = write_pdf(
        &one_page(&fonts, f, "R"),
        &fonts,
        &ImageStore::new(),
        &kpse,
        &uncompressed(),
    )
    .unwrap();
    assert!(find(&pdf, b"/Subtype /Type3"));
}
