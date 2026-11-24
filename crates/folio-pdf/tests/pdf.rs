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

// SPEC §8: images are placed as image XObjects.
#[test]
fn s8_png_image() {
    let Some((kpse, fonts, _)) = setup() else {
        return;
    };
    let Some(png) = kpse
        .search()
        .find("example-image.png", folio_data::FileFormat::Tex)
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
        // a filled quarter disc in its own colour (tcolorbox frames)
        Whatsit::Fill(Box::new(FillPath {
            color: Color::Gray(32_768),
            even_odd: false,
            segments: vec![
                PathSeg::MoveTo(Scaled::ZERO, Scaled::ZERO),
                PathSeg::LineTo(Scaled::pt(10), Scaled::ZERO),
                PathSeg::CurveTo([
                    (Scaled::pt(10), Scaled::pt(5)),
                    (Scaled::pt(5), Scaled::pt(10)),
                    (Scaled::ZERO, Scaled::pt(10)),
                ]),
                PathSeg::Close,
            ],
        })),
        // a dashed, round-capped stroke in its own colour (TikZ lines, ADR-0015)
        Whatsit::Stroke(Box::new(StrokePath {
            color: Color::Rgb(0, 0, 65_536),
            width: Scaled::pt(2),
            cap: LineCap::Round,
            join: LineJoin::Bevel,
            dash: vec![Scaled::pt(3), Scaled::pt(3)],
            dash_phase: Scaled::ZERO,
            segments: vec![
                PathSeg::MoveTo(Scaled::ZERO, Scaled::ZERO),
                PathSeg::LineTo(Scaled::pt(20), Scaled::pt(5)),
            ],
        })),
        // a SyncTeX point (SPEC §9.4): a record of the SyncTeX file only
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
            | Whatsit::Fill(_)
            | Whatsit::Stroke(_)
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
    assert_eq!(every_whatsit().len(), 14);
    let par = ParParams::default();
    let mut v = VListBuilder::new();
    let red = Color::Rgb(65_536, 0, 0);
    for i in 0..60 {
        let mut b = HListBuilder::new(&fonts, rm, TextParams::default());
        b.indent(Scaled::pt(15));
        b.push(wnode(Whatsit::Save));
        b.push(wnode(every_whatsit()[5].clone()));
        b.push(wnode(every_whatsit()[13].clone()));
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
        b.push(wnode(every_whatsit()[11].clone()));
        b.push(wnode(every_whatsit()[12].clone()));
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
    // a filled path keeps the stream's colour: it is drawn between q and Q in its own
    // colour, with the curve operator
    assert!(inner.contains("q 0.5 g 0.5 G\n"), "fill colour inside q");
    assert!(inner.contains(" c\nh\nf\nQ\n"), "path closed and filled");
    // a stroked path: its colour, width, cap, join and dash inside q, then `S`
    assert!(
        inner.contains("q 0 0 1 rg 0 0 1 RG 1.9925 w 1 J 2 j [2.9888 2.9888] 0 d\n"),
        "stroke state inside q"
    );
    assert!(inner.contains(" l\nS\nQ\n"), "path stroked");
    // the link resolves through the typed `Dest` (no in-band prefix)
    assert!(text.contains("/S /GoTo"), "links to the anchor `x`");
}

// SPEC §9.4: the SyncTeX records change nothing in the PDF. Every line with glyphs is a
// box: a paragraph's first line has its point, the continuation lines (also at the top of
// the next page) take the last point before them.
#[test]
fn s9_4_synctex_records_leave_the_pdf_unchanged() {
    let Some((kpse, fonts, rm)) = setup() else {
        return;
    };
    let par = ParParams::default();
    let mut v = VListBuilder::new();
    for i in 0..40u32 {
        let mut b = HListBuilder::new(&fonts, rm, TextParams::default());
        b.indent(Scaled::pt(15));
        b.push(Node::Whatsit(Box::new(Whatsit::Source(i))));
        b.text(&format!("Paragraph {i}: the office of Mr. Bennet (a fine fellow) is quite difficult to find, though it is well known to all of the town."));
        let p = break_paragraph(b.finish(), &par, &fonts, None);
        v.append_paragraph(p, &par);
    }
    let pages: Vec<PageBox> = build_pages(v.finish(), &PageParams::default())
        .into_iter()
        .map(|p| compose_page(p, &PageLayout::default(), vec![], vec![]))
        .collect();
    assert!(pages.len() >= 2);
    let opts = PdfOptions::default();
    let pdf = write_pdf(&pages, &fonts, &ImageStore::new(), &kpse, &opts).unwrap();
    let (synced, sync) =
        folio_pdf::write_pdf_synced(&pages, &fonts, &ImageStore::new(), &kpse, &opts).unwrap();
    assert_eq!(pdf, synced, "the PDF must not depend on SyncTeX");
    assert_eq!(sync.len(), pages.len());
    let boxes: Vec<_> = sync.iter().flat_map(|p| &p.boxes).collect();
    let points: Vec<u32> = boxes
        .iter()
        .flat_map(|b| &b.points)
        .map(|p| p.source)
        .collect();
    assert_eq!(
        points,
        (0..40).collect::<Vec<_>>(),
        "one point per paragraph"
    );
    // sources never go back, and every paragraph has a continuation line
    assert!(boxes.windows(2).all(|w| w[0].source <= w[1].source));
    assert!(boxes.len() > 40, "{}", boxes.len());
    // the first box of the second page continues the last paragraph of the first
    let last = sync[0].boxes.last().unwrap().source;
    assert!(sync[1].boxes[0].source >= last);
}

// SPEC §8: a link broken across lines gets one rectangle per line, and links go to
// named destinations in the catalog's /Dests name tree (renamed by `dest_names`).
#[test]
fn s8_links_per_line_and_named_destinations() {
    let Some((kpse, fonts, rm)) = setup() else {
        return;
    };
    let par = ParParams {
        hsize: Scaled::pt(150),
        ..ParParams::default()
    };
    let mut v = VListBuilder::new();
    let mut b = HListBuilder::new(&fonts, rm, TextParams::default());
    b.push(wnode(Whatsit::Dest { name: "@a1".into() }));
    b.text("Before ");
    b.push(wnode(Whatsit::LinkStart {
        target: LinkTarget::Dest("@a1".into()),
    }));
    b.text("a long link text that has to be broken over several lines of this narrow paragraph");
    b.push(wnode(Whatsit::LinkEnd));
    b.text(" after.");
    let p = break_paragraph(b.finish(), &par, &fonts, None);
    let lines = p.lines.len();
    assert!(lines >= 3, "the paragraph has {lines} lines");
    v.append_paragraph(p, &par);
    let pages: Vec<PageBox> = build_pages(v.finish(), &PageParams::default())
        .into_iter()
        .map(|p| compose_page(p, &PageLayout::default(), vec![], vec![]))
        .collect();
    let opts = PdfOptions {
        compress_level: 0,
        dest_names: [("@a1".to_string(), "section.1".to_string())].into(),
        ..PdfOptions::default()
    };
    let pdf = write_pdf(&pages, &fonts, &ImageStore::new(), &kpse, &opts).unwrap();
    let text = String::from_utf8_lossy(&pdf);
    let annots = text.matches("/Subtype /Link").count();
    assert_eq!(annots, lines, "one rectangle per line of the link");
    assert_eq!(
        text.matches("/A << /S /GoTo /D (section.1) >>").count(),
        lines
    );
    assert!(text.contains("/Names << /Dests "));
    assert!(text.contains("<< /Names [ (section.1) ["));
}

fn fixture(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/corpus/fixtures")
        .join(name)
}

// SPEC §8: a JPEG is copied as DCTDecode, a PDF page becomes a Form XObject with its
// resources copied, and a page that does not exist is an error.
#[test]
fn s8_jpeg_and_pdf_inclusion() {
    let Some((kpse, fonts, _)) = setup() else {
        return;
    };
    let mut images = ImageStore::new();
    let (jpg, jinfo) = images.add(fixture("photo.jpg")).unwrap();
    assert_eq!((jinfo.width, jinfo.height, jinfo.form), (120, 80, false));
    let (form, finfo) = images.add(fixture("figure.pdf")).unwrap();
    assert!(finfo.form);
    // figure.pdf's crop box is 154.005 × 111.542 bp
    assert_eq!(
        finfo.natural_size().0,
        Scaled((154.005 * 65_781.76f64).round() as i32)
    );
    let err = images
        .add_page(fixture("figure.pdf"), 2, folio_pdf::PdfBox::Crop)
        .unwrap_err();
    assert!(err.to_string().contains("page 2 does not exist"), "{err}");
    let node = |id: ImageId| {
        Node::Image(Box::new(ImageNode {
            image: id,
            width: Scaled::pt(50),
            height: Scaled::pt(40),
            depth: Scaled::ZERO,
        }))
    };
    let line = hpack(
        vec![node(jpg), node(form)],
        PackSpec::Natural,
        &PackParams::default(),
    )
    .node;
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
    let opts = PdfOptions {
        compress_level: 0,
        ..PdfOptions::default()
    };
    let pdf = write_pdf(&[page], &fonts, &images, &kpse, &opts).unwrap();
    assert!(find(&pdf, b"/Filter /DCTDecode"));
    assert!(find(
        &pdf,
        b"/Subtype /Form /FormType 1 /BBox [0 0 154.005 111.542]"
    ));
    // the included page's fonts are copied, embedded font programs and all
    assert!(find(&pdf, b"/BaseFont /FFANCX+CMMI10"));
    assert!(find(&pdf, b"/FontFile"));
    assert!(find(&pdf, b"/Im2 Do"));
}
