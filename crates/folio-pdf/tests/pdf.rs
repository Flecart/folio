//! Spec tests for SPEC §8 (PDF output). Skipped when the TeX fonts are not
//! installed.
#![allow(clippy::unwrap_used, clippy::wildcard_imports)]

use folio_layout::*;
use folio_pdf::{write_pdf, DocInfo, ImageStore, Outline, PdfOptions};

fn setup() -> Option<(KpseResolver, FontStore, FontId)> {
    let kpse = KpseResolver::new("pdflatex");
    let mut fonts = FontStore::new();
    let rm = folio_testkit::require(
        fonts.load(&kpse, "cmr10", FontSize::Design).ok(),
        "cmr10.tfm",
    )?;
    Some((kpse, fonts, rm))
}

fn pages(fonts: &FontStore, rm: FontId, n: usize) -> Vec<PageBox> {
    let par = ParParams::default();
    let mut v = VListBuilder::new();
    for i in 0..n * 10 {
        let mut b = HListBuilder::new(fonts, rm, TextParams::default());
        b.indent(Scaled::pt(15));
        b.text(&format!("Paragraph {i}: the office of Mr. Bennet (a fine fellow) is quite difficult to find, though it is well known."));
        let p = break_paragraph(b.finish(), &par, fonts, None);
        v.append_paragraph(p, &par);
    }
    build_pages(v.finish(), &PageParams::default())
        .into_iter()
        .map(|p| compose_page(p, &PageLayout::default(), vec![], vec![]))
        .collect()
}

fn find(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

// SPEC §8: PDF 1.5 with object streams and an xref stream.
#[test]
fn s8_writes_pdf15_with_object_streams() {
    let Some((kpse, fonts, rm)) = setup() else {
        return;
    };
    let pdf = write_pdf(
        &pages(&fonts, rm, 1),
        &fonts,
        &ImageStore::new(),
        &kpse,
        &PdfOptions::default(),
    )
    .unwrap();
    assert!(pdf.starts_with(b"%PDF-1.5\n"));
    assert!(find(&pdf, b"/Type /ObjStm"));
    assert!(find(&pdf, b"/Type /XRef"));
    assert!(pdf.ends_with(b"%%EOF\n"));
    assert!(
        !find(&pdf, b"/CreationDate"),
        "no timestamp unless requested"
    );
}

// SPEC §8: deterministic output; SOURCE_DATE_EPOCH-style dates.
#[test]
fn s8_output_is_deterministic() {
    let Some((kpse, fonts, rm)) = setup() else {
        return;
    };
    let p = pages(&fonts, rm, 2);
    let opts = PdfOptions {
        creation_date: Some(1_700_000_000),
        ..PdfOptions::default()
    };
    let a = write_pdf(&p, &fonts, &ImageStore::new(), &kpse, &opts).unwrap();
    let b = write_pdf(&p, &fonts, &ImageStore::new(), &kpse, &opts).unwrap();
    assert_eq!(a, b);
    let unc = PdfOptions {
        compress_level: 0,
        ..opts
    };
    let u = write_pdf(&p, &fonts, &ImageStore::new(), &kpse, &unc).unwrap();
    assert!(find(&u, b"/CreationDate (D:20231114221320Z)"));
}

// SPEC §8: fonts are subset Type 1 with /Widths and ToUnicode; text uses TJ.
#[test]
fn s8_fonts_and_text_content() {
    let Some((kpse, fonts, rm)) = setup() else {
        return;
    };
    let opts = PdfOptions {
        compress_level: 0,
        info: DocInfo {
            title: Some("Test (1)".into()),
            ..DocInfo::default()
        },
        outlines: vec![Outline {
            title: "Start".into(),
            page: 0,
            children: vec![],
        }],
        ..PdfOptions::default()
    };
    let pdf = write_pdf(
        &pages(&fonts, rm, 1),
        &fonts,
        &ImageStore::new(),
        &kpse,
        &opts,
    )
    .unwrap();
    assert!(find(&pdf, b"/FontFile"));
    assert!(find(&pdf, b"/Widths"));
    assert!(find(&pdf, b"/ToUnicode"));
    assert!(find(&pdf, b"+CMR10"), "subset tag");
    assert!(find(&pdf, b"/F1 9.9626 Tf"));
    assert!(find(&pdf, b"]TJ"));
    assert!(find(&pdf, b"/Title (Test \\(1\\))"));
    assert!(find(&pdf, b"/Type /Outlines"));
}

// SPEC §8: pdftotext reads back the typeset text (if poppler is installed).
#[test]
fn s8_text_extracts() {
    let Some((kpse, fonts, rm)) = setup() else {
        return;
    };
    let pdf = write_pdf(
        &pages(&fonts, rm, 1),
        &fonts,
        &ImageStore::new(),
        &kpse,
        &PdfOptions::default(),
    )
    .unwrap();
    let dir = std::env::temp_dir().join(format!("folio-pdf-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("t.pdf");
    std::fs::write(&f, &pdf).unwrap();
    let Ok(out) = std::process::Command::new("pdftotext")
        .arg(&f)
        .arg("-")
        .output()
    else {
        return;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("Paragraph 0: the office of Mr. Bennet"),
        "{text}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// SPEC §8: images are placed through slimtex-images.
#[test]
fn s8_png_image() {
    let Some((kpse, fonts, _)) = setup() else {
        return;
    };
    let Some(png) = kpse
        .kpse()
        .find_file("example-image.png", slimtex_kpse_format())
    else {
        folio_testkit::skip("example-image.png (mwe)");
        return;
    };
    let mut images = ImageStore::new();
    let (id, info) = images.add(png).unwrap();
    let (w, h) = info.natural_size();
    let img = Node::Image(Box::new(ImageNode {
        image: id,
        width: w.div_int(4),
        height: h.div_int(4),
        depth: Scaled::ZERO,
    }));
    let line = hpack(vec![img], PackSpec::Natural, &PackParams::default()).node;
    let content = vpack(
        vec![line.into_hlist()],
        PackSpec::Natural,
        Scaled::MAX_DIMEN,
        &PackParams::default(),
    )
    .node;
    let page = PageBox {
        width: Scaled::pt(600),
        height: Scaled::pt(800),
        x: Scaled::pt(72),
        y: Scaled::pt(72),
        content,
    };
    let pdf = write_pdf(
        &[page],
        &fonts,
        &images,
        &kpse,
        &PdfOptions {
            compress_level: 0,
            ..PdfOptions::default()
        },
    )
    .unwrap();
    assert!(find(&pdf, b"/Subtype /Image"));
    assert!(find(&pdf, b"/Im1 Do"));
}

fn slimtex_kpse_format() -> slimtex_kpse::FileFormat {
    slimtex_kpse::FileFormat::Tex
}

/// Every whatsit variant (the exhaustive match makes this test fail to compile
/// when a variant is added, so the contract test below covers it).
fn every_whatsit() -> Vec<Whatsit> {
    let all = vec![
        Whatsit::Language {
            lang: 0,
            left_min: 2,
            right_min: 3,
        },
        Whatsit::LinkStart {
            target: LinkTarget::Dest("x".into()),
        },
        Whatsit::LinkEnd,
        Whatsit::Dest { name: "x".into() },
        Whatsit::Save,
        Whatsit::SetMatrix {
            a: 65_536,
            b: 0,
            c: 0,
            d: 65_536,
        },
        Whatsit::Restore,
        // balanced: Set replaces the colour pushed just before
        Whatsit::Color(ColorOp::Push(Color::Rgb(65_536, 0, 0))),
        Whatsit::Color(ColorOp::Set(Color::Gray(0))),
        Whatsit::Color(ColorOp::Pop),
        Whatsit::Marker(MarkerId(7)),
        Whatsit::Source(42),
    ];
    for w in &all {
        match w {
            Whatsit::Language { .. }
            | Whatsit::LinkStart { .. }
            | Whatsit::LinkEnd
            | Whatsit::Dest { .. }
            | Whatsit::Save
            | Whatsit::SetMatrix { .. }
            | Whatsit::Restore
            | Whatsit::Color(_)
            | Whatsit::Marker(_)
            | Whatsit::Source(_) => {}
        }
    }
    all
}

fn wnode(w: Whatsit) -> Node {
    Node::Whatsit(Box::new(w))
}

// SPEC §6.6, §8 (IR contract, node.rs): every whatsit goes through hpack, line
// breaking, page building and both hlist and vlist output; the content streams
// keep q/Q balanced, and a colour pushed before a page break is reinstated on
// the next page.
#[test]
fn s6_6_ir_contract_whatsits_through_the_pipeline() {
    let Some((kpse, fonts, rm)) = setup() else {
        return;
    };
    assert_eq!(every_whatsit().len(), 12);
    let par = ParParams::default();
    let mut v = VListBuilder::new();
    let red = Color::Rgb(65_536, 0, 0);
    for i in 0..60 {
        let mut b = HListBuilder::new(&fonts, rm, TextParams::default());
        b.indent(Scaled::pt(15));
        b.push(wnode(Whatsit::Save));
        b.push(wnode(every_whatsit()[5].clone()));
        b.text("Scaled words");
        b.push(wnode(Whatsit::Restore));
        if i == 3 {
            // red from here to paragraph 50, across page breaks
            b.push(wnode(Whatsit::Color(ColorOp::Push(red))));
        }
        b.push(wnode(every_whatsit()[0].clone()));
        b.push(wnode(every_whatsit()[1].clone()));
        b.text(&format!(
            "Paragraph {i}: a link and the office of Mr. Bennet, which is quite difficult to find."
        ));
        b.push(wnode(Whatsit::LinkEnd));
        if i == 50 {
            b.push(wnode(Whatsit::Color(ColorOp::Pop)));
        }
        b.push(wnode(every_whatsit()[3].clone()));
        b.push(wnode(every_whatsit()[10].clone()));
        let packed = hpack(b.finish(), PackSpec::Natural, &PackParams::default());
        // through hpack, then line breaking of the same material
        let list = packed.node.list;
        let p = break_paragraph(list, &par, &fonts, None);
        v.append_paragraph(p, &par);
        // whatsits directly in the vertical list
        for w in every_whatsit() {
            v.push(wnode(w));
        }
    }
    let pages: Vec<PageBox> = build_pages(v.finish(), &PageParams::default())
        .into_iter()
        .map(|p| compose_page(p, &PageLayout::default(), vec![], vec![]))
        .collect();
    assert!(pages.len() >= 3, "needs page breaks inside the red region");
    let opts = PdfOptions {
        compress_level: 0,
        ..PdfOptions::default()
    };
    let pdf = write_pdf(&pages, &fonts, &ImageStore::new(), &kpse, &opts).unwrap();
    let text = String::from_utf8_lossy(&pdf);
    let mut streams = Vec::new();
    for part in text.split(">>\nstream\n").skip(1) {
        if let Some(end) = part.find("\nendstream") {
            let s = &part[..end];
            if s.starts_with("BT\n") || s.contains(" Tf\n1 0 0 1 ") {
                streams.push(s.to_string());
            }
        }
    }
    assert_eq!(streams.len(), pages.len());
    for (k, s) in streams.iter().enumerate() {
        let mut depth = 0i32;
        for l in s.lines() {
            for tok in l.split_whitespace() {
                match tok {
                    "q" => depth += 1,
                    "Q" => depth -= 1,
                    _ => {}
                }
                assert!(depth >= 0, "page {k}: Q without q");
            }
        }
        assert_eq!(depth, 0, "page {k}: unbalanced q/Q");
    }
    // the red region starts on page 1 and ends later; every page in between
    // reinstates it before its first text
    let red_ops = "1 0 0 rg 1 0 0 RG";
    let inner = &streams[1];
    let first_red = inner.find(red_ops).expect("page 2 is red");
    let first_text = inner.find("TJ").expect("page 2 has text");
    assert!(
        first_red < first_text,
        "colour reinstated at the top of page 2"
    );
    let last = streams.last().unwrap();
    assert!(
        last.contains("0 g 0 G"),
        "the colour is popped back to black"
    );
    // the link resolves through the typed `Dest` (no in-band prefix)
    assert!(text.contains("/S /GoTo"), "links to the anchor `x`");
}
