//! Integration tests running the PDF tools through the real engine.

use dogubako_core::testing::TestHarness;
use lopdf::{dictionary, Document, Object, Stream};
use serde_json::json;
use std::path::Path;

fn harness() -> TestHarness {
    TestHarness::new(crate::tools())
}

/// Build an n-page PDF where page i shows "Page i" (and optional big text).
fn make_pdf(path: &Path, n: u32, big: Option<&str>) {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(
        dictionary! {"Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica"},
    );
    let mut kids = vec![];
    for i in 1..=n {
        let mut content = format!("BT /F1 24 Tf 72 700 Td (Page {i}) Tj ET\n");
        if let Some(t) = big {
            content.push_str(&format!("BT /F1 64 Tf 60 400 Td ({t}) Tj ET\n"));
        }
        let c = doc.add_object(Stream::new(dictionary! {}, content.into_bytes()));
        let page = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Contents" => c,
            "Resources" => dictionary! {"Font" => dictionary! {"F1" => font_id}},
        });
        kids.push(Object::Reference(page));
    }
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {"Type" => "Pages", "Kids" => kids, "Count" => n as i64}),
    );
    let cat = doc.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages_id});
    doc.trailer.set("Root", cat);
    let info = doc.add_object(dictionary! {"Title" => Object::string_literal("Original")});
    doc.trailer.set("Info", info);
    doc.save(path).unwrap();
}

/// One-page PDF with a text field "name" and a checkbox "agree".
fn make_form(path: &Path) {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let page_id = doc.new_object_id();
    let font_id = doc.add_object(
        dictionary! {"Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica"},
    );
    let on = doc.add_object(Stream::new(dictionary! {"Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 20.into(), 20.into()]}, b"0 0 1 rg 2 2 16 16 re f".to_vec()));
    let off = doc.add_object(Stream::new(dictionary! {"Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 20.into(), 20.into()]}, b"".to_vec()));
    let name = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Widget", "FT" => "Tx", "T" => Object::string_literal("name"),
        "Rect" => vec![100.into(), 600.into(), 300.into(), 620.into()], "P" => page_id, "DA" => Object::string_literal("/Helv 12 Tf 0 g"),
    });
    let agree = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Widget", "FT" => "Btn", "T" => Object::string_literal("agree"),
        "Rect" => vec![100.into(), 550.into(), 120.into(), 570.into()], "P" => page_id, "V" => "Off", "AS" => "Off",
        "AP" => dictionary! {"N" => dictionary! {"Yes" => on, "Off" => off}},
    });
    let c = doc.add_object(Stream::new(
        dictionary! {},
        b"BT /F1 12 Tf 20 700 Td (Form) Tj ET".to_vec(),
    ));
    doc.objects.insert(page_id, Object::Dictionary(dictionary! {
        "Type" => "Page", "Parent" => pages_id, "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        "Contents" => c, "Resources" => dictionary! {"Font" => dictionary! {"F1" => font_id}}, "Annots" => vec![name.into(), agree.into()],
    }));
    doc.objects.insert(
        pages_id,
        Object::Dictionary(
            dictionary! {"Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1},
        ),
    );
    let form = dictionary! {"Fields" => vec![name.into(), agree.into()], "DA" => Object::string_literal("/Helv 0 Tf 0 g"), "DR" => dictionary! {"Font" => dictionary! {"Helv" => font_id}}};
    let cat =
        doc.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages_id, "AcroForm" => form});
    doc.trailer.set("Root", cat);
    doc.save(path).unwrap();
}

fn pages(p: &Path) -> usize {
    Document::load(p).unwrap().get_pages().len()
}

fn text_of(h: &TestHarness, p: &Path) -> String {
    let _ = h;
    dogubako_pdf_text::extract_all(std::fs::read(p).unwrap(), dogubako_pdf_text::Mode::Reading)
        .unwrap_or_default()
}

fn s(p: &Path) -> String {
    p.to_string_lossy().to_string()
}

#[test]
fn specs_are_consistent() {
    let tools = crate::tools();
    let mut ids = std::collections::HashSet::new();
    for t in &tools {
        let sp = t.spec();
        assert!(sp.id.starts_with("pdf."), "{}", sp.id);
        assert!(ids.insert(sp.id.clone()), "duplicate {}", sp.id);
        assert!(!sp.description.is_empty(), "{}", sp.id);
        for p in &sp.params {
            assert!(
                p.name.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
                "{}.{}",
                sp.id,
                p.name
            );
        }
    }
    assert!(tools.len() >= 25);
}

#[tokio::test]
async fn merge_split_extract() {
    let h = harness();
    if !h.available("pdf.merge") {
        return;
    }
    let a = h.path("a.pdf");
    let b = h.path("b.pdf");
    make_pdf(&a, 2, None);
    make_pdf(&b, 3, None);
    let out = h
        .run(
            "pdf.merge",
            json!({"input": [s(&a), s(&b)], "ranges": "1\n2-3"}),
        )
        .await
        .unwrap();
    assert_eq!(pages(&out.artifacts[0].path), 3);
    assert_eq!(out.data["pages"], 3);
    let out = h
        .run("pdf.merge", json!({"input": [s(&a), s(&b)]}))
        .await
        .unwrap();
    assert_eq!(pages(&out.artifacts[0].path), 5);
    let merged = out.artifacts[0].path.clone();
    // Bad range syntax never reaches qpdf.
    let err = h
        .run(
            "pdf.merge",
            json!({"input": [s(&a), s(&b)], "ranges": "1-9"}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid_input");
    let err = h
        .run("pdf.merge", json!({"input": [s(&a)]}))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid_input");

    let out = h
        .run(
            "pdf.split",
            json!({"input": s(&merged), "mode": "every", "every": 2}),
        )
        .await
        .unwrap();
    assert_eq!(out.artifacts.len(), 3);
    assert_eq!(pages(&out.artifacts[0].path), 2);
    assert_eq!(pages(&out.artifacts[2].path), 1);
    let out = h
        .run("pdf.split", json!({"input": s(&merged), "mode": "single"}))
        .await
        .unwrap();
    assert_eq!(out.artifacts.len(), 5);
    let out = h
        .run(
            "pdf.split",
            json!({"input": s(&merged), "mode": "ranges", "ranges": "1-2; 5\n3-4"}),
        )
        .await
        .unwrap();
    assert_eq!(out.artifacts.len(), 3);
    assert_eq!(pages(&out.artifacts[1].path), 1);

    let out = h
        .run(
            "pdf.extract_pages",
            json!({"input": s(&merged), "pages": "2,4-z"}),
        )
        .await
        .unwrap();
    assert_eq!(pages(&out.artifacts[0].path), 3);
    for bad in ["0", "1-99", "abc", "--help", "1;2"] {
        let err = h
            .run(
                "pdf.extract_pages",
                json!({"input": s(&merged), "pages": bad}),
            )
            .await
            .unwrap_err();
        assert_eq!(err.code(), "invalid_input", "{bad}");
    }
    let out = h
        .run(
            "pdf.delete_pages",
            json!({"input": s(&merged), "pages": "1,3"}),
        )
        .await
        .unwrap();
    assert_eq!(pages(&out.artifacts[0].path), 3);
    let err = h
        .run(
            "pdf.delete_pages",
            json!({"input": s(&merged), "pages": "1-z"}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid_input");

    // Not a PDF.
    let junk = h.write("junk.pdf", b"hello, not a pdf");
    let err = h
        .run(
            "pdf.extract_pages",
            json!({"input": s(&junk), "pages": "1"}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid_input");
}

#[tokio::test]
async fn reorder_rotate() {
    let h = harness();
    if !h.available("pdf.reorder") || !h.available("pdf.extract_text") {
        return;
    }
    let a = h.path("a.pdf");
    make_pdf(&a, 3, None);
    let out = h
        .run("pdf.reorder", json!({"input": s(&a), "reverse": true}))
        .await
        .unwrap();
    let t = text_of(&h, &out.artifacts[0].path);
    let (p3, p1) = (t.find("Page 3").unwrap(), t.find("Page 1").unwrap());
    assert!(p3 < p1, "reversed order expected: {t}");
    let out = h
        .run("pdf.reorder", json!({"input": s(&a), "order": "2,2,1"}))
        .await
        .unwrap();
    assert_eq!(pages(&out.artifacts[0].path), 3);
    let err = h
        .run("pdf.reorder", json!({"input": s(&a)}))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid_input");

    let out = h
        .run(
            "pdf.rotate",
            json!({"input": [s(&a)], "angle": "90", "pages": "1"}),
        )
        .await
        .unwrap();
    let doc = Document::load(&out.artifacts[0].path).unwrap();
    let ids: Vec<_> = doc.get_pages().into_values().collect();
    let rot = |id| {
        doc.get_dictionary(id)
            .unwrap()
            .get(b"Rotate")
            .ok()
            .and_then(|o| o.as_i64().ok())
            .unwrap_or(0)
    };
    assert_eq!(rot(ids[0]), 90);
    assert_eq!(rot(ids[1]), 0);
}

#[tokio::test]
async fn protect_unlock_roundtrip() {
    let h = harness();
    if !h.available("pdf.protect") {
        return;
    }
    let a = h.path("a.pdf");
    make_pdf(&a, 2, None);
    let out = h.run("pdf.protect", json!({"input": [s(&a)], "user_password": "open sesame", "owner_password": "owner-pw", "allow": ["print"]})).await.unwrap();
    let locked = out.artifacts[0].path.clone();
    let raw = std::fs::read(&locked).unwrap();
    assert!(
        raw.windows(8).any(|w| w == b"/Encrypt"),
        "output must be encrypted"
    );
    // Same passwords are rejected.
    let err = h
        .run(
            "pdf.protect",
            json!({"input": [s(&a)], "user_password": "x", "owner_password": "x"}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid_input");
    // Native editing refuses encrypted input instead of stripping protection.
    let err = h
        .run(
            "pdf.metadata_edit",
            json!({"input": [s(&locked)], "title": "x"}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid_input");
    let err = h
        .run(
            "pdf.unlock",
            json!({"input": [s(&locked)], "password": "wrong"}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid_input", "{err}");
    let err = h
        .run("pdf.unlock", json!({"input": [s(&locked)]}))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid_input");
    let out = h
        .run(
            "pdf.unlock",
            json!({"input": [s(&locked)], "password": "open sesame"}),
        )
        .await
        .unwrap();
    let doc = Document::load(&out.artifacts[0].path).unwrap();
    assert!(!doc.is_encrypted());
    assert_eq!(doc.get_pages().len(), 2);
}

#[tokio::test]
async fn compress_linearize_repair_flatten() {
    let h = harness();
    if !h.available("pdf.compress") {
        return;
    }
    let a = h.path("a.pdf");
    make_pdf(&a, 4, Some("BIG TEXT"));
    // Image downsampling needs Ghostscript; lossless repacking does not.
    let preset = if which("gs").is_ok() {
        "screen"
    } else {
        "lossless"
    };
    let out = h
        .run("pdf.compress", json!({"input": [s(&a)], "preset": preset}))
        .await
        .unwrap();
    assert!(out.artifacts[0].size <= std::fs::metadata(&a).unwrap().len());
    assert_eq!(pages(&out.artifacts[0].path), 4);
    assert_eq!(out.data["table"]["rows"].as_array().unwrap().len(), 1);

    let out = h
        .run("pdf.linearize", json!({"input": [s(&a)]}))
        .await
        .unwrap();
    let head = std::fs::read(&out.artifacts[0].path).unwrap();
    assert!(head[..1024.min(head.len())]
        .windows(11)
        .any(|w| w == b"/Linearized"));

    // Damage the xref offsets: qpdf reconstructs the file.
    let mut bytes = std::fs::read(&a).unwrap();
    let pos = bytes.windows(9).rposition(|w| w == b"startxref").unwrap();
    bytes.truncate(pos);
    bytes.extend_from_slice(b"startxref\n999999\n%%EOF\n");
    let broken = h.write("broken.pdf", &bytes);
    let out = h
        .run("pdf.repair", json!({"input": [s(&broken)]}))
        .await
        .unwrap();
    assert_eq!(pages(&out.artifacts[0].path), 4);

    let form = h.path("form.pdf");
    make_form(&form);
    let out = h
        .run("pdf.flatten", json!({"input": [s(&form)]}))
        .await
        .unwrap();
    let doc = Document::load(&out.artifacts[0].path).unwrap();
    let page = *doc.get_pages().values().next().unwrap();
    // The checkbox (which has an appearance) is merged into the page content.
    assert!(doc
        .get_page_annotations(page)
        .map(|a| a.len() < 2)
        .unwrap_or(true));
}

#[tokio::test]
async fn compress_grayscale_keeps_the_conversion() {
    let h = harness();
    if !h.available("pdf.compress") || which("gs").is_err() {
        return;
    }
    let a = h.path("a.pdf");
    make_pdf(&a, 2, Some("GRAY ME"));
    // Lossless + grayscale: the Ghostscript rewrite may be larger than the
    // qpdf-only or original file, but it is the only one that is grayscale.
    let out = h
        .run(
            "pdf.compress",
            json!({"input": [s(&a)], "preset": "lossless", "grayscale": true}),
        )
        .await
        .unwrap();
    let method = out.data["table"]["rows"][0][4]
        .as_str()
        .unwrap()
        .to_string();
    assert!(method.starts_with("ghostscript"), "method was {method}");
    assert_eq!(pages(&out.artifacts[0].path), 2);
}

#[tokio::test]
async fn text_images_info() {
    let h = harness();
    if !h.available("pdf.extract_text") {
        return;
    }
    let a = h.path("doc.pdf");
    make_pdf(&a, 3, None);
    let out = h
        .run(
            "pdf.extract_text",
            json!({"input": [s(&a)], "first_page": 2, "last_page": 2}),
        )
        .await
        .unwrap();
    let t = out.text.unwrap();
    assert!(t.contains("Page 2") && !t.contains("Page 3"), "{t}");
    let err = h
        .run(
            "pdf.extract_text",
            json!({"input": [s(&a)], "first_page": 9}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid_input");

    let out = h
        .run(
            "pdf.to_images",
            json!({"input": [s(&a)], "dpi": 72, "pages": "1-2"}),
        )
        .await
        .unwrap();
    assert_eq!(out.artifacts.len(), 2);
    assert_eq!(
        image::image_dimensions(&out.artifacts[0].path).unwrap(),
        (612, 792)
    );
    let out = h
        .run(
            "pdf.to_images",
            json!({"input": [s(&a)], "dpi": 36, "format": "jpeg", "pages": "3"}),
        )
        .await
        .unwrap();
    assert_eq!(out.artifacts.len(), 1);
    assert!(out.artifacts[0].name.ends_with(".jpg"));

    let out = h
        .run(
            "pdf.to_images",
            json!({"input": [s(&a)], "dpi": 36, "pages": "1", "transparent": true}),
        )
        .await
        .unwrap();
    let img = image::open(&out.artifacts[0].path).unwrap().to_rgba8();
    assert_eq!(
        img.get_pixel(0, 0)[3],
        0,
        "background should be transparent"
    );
    assert!(
        img.pixels().any(|p| p[3] > 0),
        "page text should still be drawn"
    );
    let out = h
        .run(
            "pdf.to_images",
            json!({"input": [s(&a)], "dpi": 36, "pages": "1", "transparent": true, "grayscale": true}),
        )
        .await
        .unwrap();
    let img = image::open(&out.artifacts[0].path).unwrap();
    assert_eq!(img.color(), image::ColorType::La8);
    assert_eq!(img.to_luma_alpha8().get_pixel(0, 0)[1], 0);
    let img = image::open(
        &h.run(
            "pdf.to_images",
            json!({"input": [s(&a)], "dpi": 36, "pages": "1"}),
        )
        .await
        .unwrap()
        .artifacts[0]
            .path,
    )
    .unwrap()
    .to_rgba8();
    assert_eq!(
        img.get_pixel(0, 0)[3],
        255,
        "default background stays opaque"
    );

    let out = h.run("pdf.info", json!({"input": s(&a)})).await.unwrap();
    assert_eq!(out.data["pages"], 3);
    assert_eq!(out.data["title"], "Original");
    assert!(out.data["page_sizes"][0]["size"]
        .as_str()
        .unwrap()
        .contains("612"));
    let b = h.path("b.pdf");
    make_pdf(&b, 2, None);
    let out = h
        .run(
            "pdf.compare_text",
            json!({"original": s(&a), "changed": s(&b)}),
        )
        .await
        .unwrap();
    assert_eq!(out.data["identical"], false);
    assert!(out.data["diff"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["tag"] == "delete" && d["text"].as_str().unwrap().contains("Page 3")));
}

fn png_with_alpha(path: &Path) {
    let img = image::RgbaImage::from_fn(40, 20, |x, _| {
        image::Rgba([255, 0, 0, if x < 20 { 255 } else { 0 }])
    });
    img.save(path).unwrap();
}

#[tokio::test]
async fn from_images_and_extract_images() {
    let h = harness();
    let png = h.path("a.png");
    png_with_alpha(&png);
    let jpg = h.path("b.jpg");
    image::RgbImage::from_pixel(30, 60, image::Rgb([0, 128, 255]))
        .save(&jpg)
        .unwrap();
    let out = h
        .run(
            "pdf.from_images",
            json!({"input": [s(&png), s(&jpg)], "page_size": "a4", "margin": 10}),
        )
        .await
        .unwrap();
    let doc = Document::load(&out.artifacts[0].path).unwrap();
    assert_eq!(doc.get_pages().len(), 2);
    let has = |filter: &[u8]| {
        doc.objects.values().any(|o| matches!(o, Object::Stream(s) if s.dict.get(b"Filter").ok().and_then(|f| f.as_name().ok()) == Some(filter) && s.dict.has(b"Width")))
    };
    assert!(has(b"DCTDecode"), "JPEG embedded directly");
    assert!(has(b"FlateDecode"), "PNG flate-compressed");
    assert!(
        doc.objects
            .values()
            .any(|o| matches!(o, Object::Stream(s) if s.dict.has(b"SMask"))),
        "alpha preserved as SMask"
    );
    // Landscape image on A4 → landscape page.
    let first = *doc.get_pages().values().next().unwrap();
    let mb = doc
        .get_dictionary(first)
        .unwrap()
        .get(b"MediaBox")
        .unwrap()
        .as_array()
        .unwrap()
        .clone();
    let w = mb[2].as_float().unwrap();
    assert!(w > 800.0, "landscape A4 expected, got width {w}");

    let bad = h.write("bad.png", b"\x89PNG\r\n\x1a\nnot really");
    let err = h
        .run("pdf.from_images", json!({"input": [s(&bad)]}))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid_input");

    if h.available("pdf.extract_images") {
        let pdf = out.artifacts[0].path.clone();
        let out = h
            .run("pdf.extract_images", json!({"input": s(&pdf)}))
            .await
            .unwrap();
        // Poppler writes the soft mask as its own file.
        let poppler = std::env::var("DOGUBAKO_PDF_RENDERER").is_ok();
        assert_eq!(
            out.artifacts.len(),
            2 + poppler as usize,
            "{:?}",
            out.artifacts
        );
        let jpeg = out
            .artifacts
            .iter()
            .find(|a| a.name.ends_with(".jpg"))
            .unwrap();
        assert_eq!(
            std::fs::read(&jpeg.path).unwrap(),
            std::fs::read(&jpg).unwrap(),
            "JPEG written as stored"
        );
        if !poppler {
            // Our extractor merges the soft mask back in as alpha.
            let png = out
                .artifacts
                .iter()
                .find(|a| a.name.ends_with(".png"))
                .unwrap();
            let img = image::open(&png.path).unwrap();
            assert!(img.color().has_alpha(), "{:?}", img.color());
        }
    }
}

#[tokio::test]
async fn watermark_and_page_numbers() {
    let h = harness();
    let a = h.path("doc.pdf");
    make_pdf(&a, 3, None);
    let out = h.run("pdf.watermark", json!({"input": [s(&a)], "text": "TOP SECRET", "pages": "2-3", "opacity": 0.5, "color": "#00ff00", "rotation": 0})).await.unwrap();
    let wm = out.artifacts[0].path.clone();
    let doc = Document::load(&wm).unwrap();
    assert_eq!(doc.get_pages().len(), 3);
    let ids: Vec<_> = doc.get_pages().into_values().collect();
    let content = |i: usize| String::from_utf8_lossy(&doc.get_page_content(ids[i])).to_string();
    assert!(!content(0).contains("TOP SECRET"));
    assert!(content(1).contains("(TOP SECRET) Tj"));
    assert!(content(1).contains("0 1 0 rg"));
    // Image watermark.
    let png = h.path("logo.png");
    png_with_alpha(&png);
    let out = h
        .run(
            "pdf.watermark",
            json!({"input": [s(&a)], "kind": "image", "image": s(&png), "scale": 30}),
        )
        .await
        .unwrap();
    assert_eq!(pages(&out.artifacts[0].path), 3);
    let err = h
        .run("pdf.watermark", json!({"input": [s(&a)], "text": "  "}))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid_input");
    let err = h
        .run("pdf.watermark", json!({"input": [s(&a)], "pages": "7"}))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid_input");

    let out = h
        .run(
            "pdf.page_numbers",
            json!({"input": [s(&a)], "format": "Page {n} of {total}", "skip_first": true}),
        )
        .await
        .unwrap();
    let numbered = out.artifacts[0].path.clone();
    let err = h
        .run(
            "pdf.page_numbers",
            json!({"input": [s(&a)], "format": "no placeholder"}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid_input");
    if h.available("pdf.extract_text") {
        let t = text_of(&h, &wm);
        assert!(
            t.contains("TOP SECRET"),
            "watermark should be real text: {t}"
        );
        let t = text_of(&h, &numbered);
        assert!(t.contains("Page 2 of 2"), "{t}");
        assert!(t.contains("Page 1 of 2"));
        assert!(!t.contains("of 3"));
        // Rendering still works after editing.
        let out = h
            .run("pdf.to_images", json!({"input": [s(&numbered)], "dpi": 20}))
            .await
            .unwrap();
        assert_eq!(out.artifacts.len(), 3);
    }
}

#[tokio::test]
async fn metadata() {
    let h = harness();
    let a = h.path("doc.pdf");
    make_pdf(&a, 1, None);
    let out = h
        .run(
            "pdf.metadata_edit",
            json!({"input": [s(&a)], "title": "Ünïcode title", "author": "Ada"}),
        )
        .await
        .unwrap();
    let doc = Document::load(&out.artifacts[0].path).unwrap();
    let info = doc
        .trailer
        .get(b"Info")
        .and_then(|o| doc.dereference(o))
        .unwrap()
        .1
        .as_dict()
        .unwrap()
        .clone();
    assert_eq!(
        crate::common::decode_text(info.get(b"Title").unwrap().as_str().unwrap()),
        "Ünïcode title"
    );
    assert_eq!(out.data["metadata"]["Author"], "Ada");
    let out = h
        .run(
            "pdf.metadata_edit",
            json!({"input": [s(&a)], "clear_all": true}),
        )
        .await
        .unwrap();
    let doc = Document::load(&out.artifacts[0].path).unwrap();
    assert!(doc.trailer.get(b"Info").is_err());

    // An indirect XMP stream must be gone from the file, not just unlinked.
    let x = h.path("xmp.pdf");
    let mut d = Document::load(&a).unwrap();
    let xmp = d.add_object(Stream::new(
        dictionary! { "Type" => "Metadata", "Subtype" => "XML" },
        b"<x:xmpmeta><dc:creator>SECRET-AUTHOR</dc:creator></x:xmpmeta>".to_vec(),
    ));
    d.catalog_mut()
        .unwrap()
        .set("Metadata", Object::Reference(xmp));
    d.save(&x).unwrap();
    let contains_marker = |path: &Path| {
        let doc = Document::load(path).unwrap();
        doc.objects.values().any(|o| match o {
            Object::Stream(st) => {
                let bytes = st
                    .decompressed_content()
                    .unwrap_or_else(|_| st.content.clone());
                bytes.windows(13).any(|w| w == b"SECRET-AUTHOR")
            }
            _ => false,
        })
    };
    assert!(contains_marker(&x));
    for params in [
        json!({"input": [s(&x)], "clear_all": true}),
        json!({"input": [s(&x)], "title": "New"}),
    ] {
        let out = h.run("pdf.metadata_edit", params).await.unwrap();
        assert!(!contains_marker(&out.artifacts[0].path));
    }
    // An indirect Info value must be gone once the field is removed or
    // replaced, not left behind as an orphaned object.
    let ind = h.path("indirect.pdf");
    let mut d = Document::load(&a).unwrap();
    let author = d.add_object(Object::string_literal("SECRET-NAME"));
    let info = d.add_object(dictionary! { "Author" => Object::Reference(author) });
    d.trailer.set("Info", Object::Reference(info));
    d.save(&ind).unwrap();
    let has_name = |path: &Path| {
        let doc = Document::load(path).unwrap();
        doc.objects.values().any(|o| match o {
            Object::String(b, _) => b.windows(11).any(|w| w == b"SECRET-NAME"),
            _ => false,
        })
    };
    assert!(has_name(&ind));
    for params in [
        json!({"input": [s(&ind)], "author": "-"}),
        json!({"input": [s(&ind)], "author": "Someone else"}),
    ] {
        let out = h.run("pdf.metadata_edit", params).await.unwrap();
        assert!(!has_name(&out.artifacts[0].path));
    }
    let err = h
        .run("pdf.metadata_edit", json!({"input": [s(&a)]}))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid_input");
}

#[tokio::test]
async fn forms() {
    let h = harness();
    let f = h.path("form.pdf");
    make_form(&f);
    let out = h
        .run("pdf.form_fields", json!({"input": s(&f)}))
        .await
        .unwrap();
    assert_eq!(out.data["count"], 2);
    let rows = out.data["table"]["rows"].as_array().unwrap();
    assert!(rows
        .iter()
        .any(|r| r[0] == "agree" && r[1] == "checkbox" && r[3] == "Yes"));
    assert!(out.data["fill_template"].get("name").is_some());
    if !h.available("pdf.form_fill") {
        return;
    }
    let out = h
        .run(
            "pdf.form_fill",
            json!({"input": s(&f), "values": {"name": "Ada Lovelace", "agree": true}}),
        )
        .await
        .unwrap();
    assert_eq!(out.data["filled"], 2);
    let doc = Document::load(&out.artifacts[0].path).unwrap();
    let fields = crate::forms::collect_fields(&doc);
    let name = fields.iter().find(|f| f.name == "name").unwrap();
    assert_eq!(name.value.as_deref(), Some("Ada Lovelace"));
    let agree = fields.iter().find(|f| f.name == "agree").unwrap();
    assert_eq!(agree.value.as_deref(), Some("Yes"));
    // Values passed as a JSON string also work; unknown fields are rejected.
    let err = h
        .run(
            "pdf.form_fill",
            json!({"input": s(&f), "values": "{\"nope\": 1}"}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid_input");
    let err = h
        .run(
            "pdf.form_fill",
            json!({"input": s(&f), "values": {"agree": "maybe"}}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid_input");
    if h.available("pdf.extract_text") {
        let out = h
            .run(
                "pdf.form_fill",
                json!({"input": s(&f), "values": {"name": "Grace"}, "flatten": true}),
            )
            .await
            .unwrap();
        assert!(text_of(&h, &out.artifacts[0].path).contains("Grace"));
    }
}

#[tokio::test]
async fn ocr() {
    let h = harness();
    if !h.available("pdf.ocr") {
        return;
    }
    let a = h.path("scan.pdf");
    make_pdf(&a, 1, Some("HELLO WORLD"));
    // Rasterize first so there is no text layer, like a real scan.
    let imgs = h
        .run("pdf.to_images", json!({"input": [s(&a)], "dpi": 150}))
        .await
        .unwrap();
    let scan = h
        .run(
            "pdf.from_images",
            json!({"input": [s(&imgs.artifacts[0].path)], "dpi": 150}),
        )
        .await
        .unwrap();
    let scanned = scan.artifacts[0].path.clone();
    assert!(!text_of(&h, &scanned).contains("HELLO"));
    let out = h
        .run("pdf.ocr", json!({"input": [s(&scanned)], "output": "text"}))
        .await
        .unwrap();
    assert!(out.text.unwrap().contains("HELLO"));
    let out = h
        .run("pdf.ocr", json!({"input": [s(&scanned)], "dpi": 200}))
        .await
        .unwrap();
    assert!(
        text_of(&h, &out.artifacts[0].path).contains("HELLO"),
        "searchable PDF"
    );
    let err = h
        .run(
            "pdf.ocr",
            json!({"input": [s(&scanned)], "languages": "eng;rm"}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid_input");
    let err = h
        .run(
            "pdf.ocr",
            json!({"input": [s(&scanned)], "languages": "zzz"}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid_input");
}

#[tokio::test]
async fn markup_conversion() {
    let h = harness();
    if !h.available("pdf.convert_markup") {
        return;
    }
    let md = h.write("notes.md", b"# Title\n\nSome *text*.\n");
    let out = h
        .run(
            "pdf.convert_markup",
            json!({"input": [s(&md)], "to": "html"}),
        )
        .await
        .unwrap();
    assert!(out.text.unwrap().contains("<h1"));
    assert!(out.artifacts[0].name.ends_with(".html"));
    // Text formats run on our own converter, without Pandoc.
    for (to, expect) in [
        ("rst", "Title\n=====\n\nSome *text*."),
        (
            "latex",
            "\\section{Title}\\label{title}\n\nSome \\emph{text}.",
        ),
        ("typst", "= Title <title>\n\nSome #emph[text]."),
        ("gfm", "# Title\n\nSome *text*."),
    ] {
        let out = h
            .run(
                "pdf.convert_markup",
                json!({"input": [s(&md)], "to": to, "standalone": false}),
            )
            .await
            .unwrap();
        let text = std::fs::read_to_string(&out.artifacts[0].path).unwrap();
        assert_eq!(text.trim_end(), expect, "{to}");
    }
    let page = h.write(
        "page.html",
        b"<html><head><title>T</title><script>x()</script></head><body><h2>Head</h2><p>A <b>b</b></p></body></html>",
    );
    let out = h
        .run(
            "pdf.convert_markup",
            json!({"input": [s(&page)], "to": "markdown", "standalone": false}),
        )
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(&out.artifacts[0].path).unwrap(),
        "## Head\n\nA **b**\n"
    );
    let out = h
        .run(
            "pdf.convert_markup",
            json!({"text": "Hello **world**", "to": "docx"}),
        )
        .await
        .unwrap();
    assert!(out.artifacts[0].name.ends_with(".docx"));
    // Local images are not embedded (no file exfiltration through outputs).
    let secret_img = h.path("secret.png");
    image::RgbImage::from_pixel(4, 4, image::Rgb([1, 2, 3]))
        .save(&secret_img)
        .unwrap();
    let md = format!("![alt text]({})\n", secret_img.display());
    let out = h
        .run("pdf.convert_markup", json!({"text": md, "to": "docx"}))
        .await
        .unwrap();
    let docx = std::fs::read(&out.artifacts[0].path).unwrap();
    assert!(
        !docx.windows(10).any(|w| w == b"word/media"),
        "image must not be embedded"
    );
    let out = h
        .run(
            "pdf.convert_markup",
            json!({"text": "# Book", "to": "epub"}),
        )
        .await
        .unwrap();
    assert!(out.artifacts[0].name.ends_with(".epub"));
    let out = h
        .run(
            "pdf.convert_markup",
            json!({"text": "# Title\n\nSome *text*.\n", "to": "odt"}),
        )
        .await
        .unwrap();
    assert!(out.artifacts[0].name.ends_with(".odt"));
    let odt = std::fs::read(&out.artifacts[0].path).unwrap();
    assert!(odt.starts_with(b"PK"));
    assert!(odt
        .windows(39)
        .any(|w| w == b"application/vnd.oasis.opendocument.text"));
    // Packages too: images inlined as data URLs are embedded, formulas become
    // equations, and the EPUB is one chapter per top-level heading.
    let dot = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgYGAAAAAEAAH2FzhVAAAAAElFTkSuQmCC";
    let md = format!("![dot]({dot})\n\n$$\\frac{{1}}{{2}}$$\n\n# One\n\n# Two\n");
    for (to, needles) in [
        ("docx", &["word/media/image1.png", "<m:f>"][..]),
        ("odt", &["Pictures/image1.png", "Object 1/content.xml"][..]),
        (
            "epub",
            &["EPUB/media/file0.png", "EPUB/text/ch003.xhtml"][..],
        ),
    ] {
        let out = h
            .run("pdf.convert_markup", json!({"text": md, "to": to}))
            .await
            .unwrap();
        let path = &out.artifacts[0].path;
        let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        let mut all = String::new();
        for i in 0..zip.len() {
            let mut f = zip.by_index(i).unwrap();
            let name = f.name().unwrap().to_string();
            all.push_str(&name);
            all.push('\n');
            if name.ends_with(".xml") {
                std::io::Read::read_to_string(&mut f, &mut all).unwrap();
            }
        }
        for n in needles {
            assert!(all.contains(n), "{to}: {n}");
        }
    }
    if which("pandoc").is_err() {
        return;
    }
    // --sandbox: documents cannot pull in other files.
    let secret = h.write("secret.txt", b"TOPSECRETVALUE");
    let tex = format!("\\input{{{}}}\n", secret.display());
    let out = h
        .run(
            "pdf.convert_markup",
            json!({"text": tex, "from": "latex", "to": "plain"}),
        )
        .await;
    if let Ok(o) = out {
        assert!(!std::fs::read_to_string(&o.artifacts[0].path)
            .unwrap()
            .contains("TOPSECRETVALUE"));
    }
    let err = h
        .run("pdf.convert_markup", json!({"to": "html"}))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid_input");
    let unknown = h.write("x.weird", b"data");
    let err = h
        .run("pdf.convert_markup", json!({"input": [s(&unknown)]}))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid_input");
}

#[tokio::test]
async fn office_conversion() {
    let h = harness();
    if !h.available("pdf.convert_document") {
        return;
    }
    let txt = h.write(
        "letter.txt",
        b"Dear reader,\nthis was converted by LibreOffice.\n",
    );
    let out = h
        .run(
            "pdf.convert_document",
            json!({"input": [s(&txt)], "format": "pdf"}),
        )
        .await
        .unwrap();
    assert!(out.artifacts[0].name.ends_with("letter.pdf"));
    assert!(std::fs::read(&out.artifacts[0].path)
        .unwrap()
        .starts_with(b"%PDF"));
    let out = h
        .run(
            "pdf.convert_document",
            json!({"input": [s(&txt)], "format": "odt"}),
        )
        .await
        .unwrap();
    assert!(out.artifacts[0].name.ends_with("letter.odt"));
    for fmt in ["xlsx", "ods", "csv", "pptx", "odp"] {
        let err = h
            .run(
                "pdf.convert_document",
                json!({"input": [s(&txt)], "format": fmt}),
            )
            .await
            .unwrap_err();
        assert_eq!(err.code(), "invalid_input", "{fmt}");
        assert!(err.to_string().contains("text document"), "{err}");
    }
    if h.available("pdf.markup_to_pdf") {
        let out = h
            .run(
                "pdf.markup_to_pdf",
                json!({"text": "# Heading\n\nBody text"}),
            )
            .await
            .unwrap();
        assert!(std::fs::read(&out.artifacts[0].path)
            .unwrap()
            .starts_with(b"%PDF"));
    }
}

/// Rendering runs in our own process: page sizes, /Rotate, encrypted files,
/// and (where Poppler is installed) a pixel comparison with pdftoppm.
#[tokio::test]
async fn to_images_builtin_renderer() {
    let h = harness();
    let a = h.path("a.pdf");
    make_pdf(&a, 2, Some("Dogubako"));
    // Rotate page 2 by 90 degrees: its image is landscape.
    let rotated = h.path("rotated.pdf");
    let mut doc = Document::load(&a).unwrap();
    let p2 = doc.get_pages()[&2];
    doc.get_object_mut(p2)
        .unwrap()
        .as_dict_mut()
        .unwrap()
        .set("Rotate", 90);
    doc.save(&rotated).unwrap();
    let out = h
        .run("pdf.to_images", json!({"input": [s(&rotated)], "dpi": 72}))
        .await
        .unwrap();
    assert_eq!(
        image::image_dimensions(&out.artifacts[0].path).unwrap(),
        (612, 792)
    );
    assert_eq!(
        image::image_dimensions(&out.artifacts[1].path).unwrap(),
        (792, 612)
    );
    // PNGs carry their resolution, like pdftoppm's.
    let raw = std::fs::read(&out.artifacts[0].path).unwrap();
    assert!(raw.windows(4).any(|w| w == b"pHYs"));

    let out = h
        .run(
            "pdf.to_images",
            json!({"input": [s(&a)], "dpi": 50, "format": "tiff", "grayscale": true}),
        )
        .await
        .unwrap();
    assert!(out.artifacts[0].name.ends_with(".tif"));
    assert_eq!(
        image::open(&out.artifacts[0].path).unwrap().color(),
        image::ColorType::L8
    );

    if h.available("pdf.protect") {
        // A permissions password alone does not stop rendering.
        let owner_only = h
            .run(
                "pdf.protect",
                json!({"input": [s(&a)], "owner_password": "owner-pw"}),
            )
            .await
            .unwrap();
        let out = h
            .run(
                "pdf.to_images",
                json!({"input": [s(&owner_only.artifacts[0].path)], "dpi": 20}),
            )
            .await
            .unwrap();
        assert_eq!(out.artifacts.len(), 2);
        // An open password does, with a clear message.
        let locked = h
            .run(
                "pdf.protect",
                json!({"input": [s(&a)], "user_password": "u", "owner_password": "o"}),
            )
            .await
            .unwrap();
        let err = h
            .run(
                "pdf.to_images",
                json!({"input": [s(&locked.artifacts[0].path)], "dpi": 20}),
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("password"), "{err}");
    }

    // Same picture as Poppler, apart from anti-aliasing.
    let Ok(pdftoppm) = which("pdftoppm") else {
        return;
    };
    let prefix = h.path("poppler");
    let status = std::process::Command::new(pdftoppm)
        .args(["-r", "100", "-png", "-f", "1", "-l", "1", "-singlefile"])
        .arg(&a)
        .arg(&prefix)
        .status()
        .unwrap();
    assert!(status.success());
    let ours = h
        .run(
            "pdf.to_images",
            json!({"input": [s(&a)], "dpi": 100, "pages": "1"}),
        )
        .await
        .unwrap();
    let theirs = image::open(prefix.with_extension("png"))
        .unwrap()
        .to_luma8();
    let ours = image::open(&ours.artifacts[0].path).unwrap().to_luma8();
    let (w, h_) = (
        ours.width().min(theirs.width()),
        ours.height().min(theirs.height()),
    );
    assert!(
        ours.width().abs_diff(theirs.width()) <= 1 && ours.height().abs_diff(theirs.height()) <= 1
    );
    let mut strong = 0u64;
    for y in 0..h_ {
        for x in 0..w {
            if ours.get_pixel(x, y)[0].abs_diff(theirs.get_pixel(x, y)[0]) > 64 {
                strong += 1;
            }
        }
    }
    let share = strong as f64 / (w as f64 * h_ as f64);
    assert!(
        share < 0.02,
        "{:.2}% of pixels differ strongly from Poppler",
        share * 100.0
    );
}

fn which(name: &str) -> Result<std::path::PathBuf, ()> {
    std::env::var_os("PATH")
        .and_then(|paths| {
            std::env::split_paths(&paths)
                .map(|p| p.join(name))
                .find(|p| p.is_file())
        })
        .ok_or(())
}

/// Three pages in a nested page tree that inherit their box, rotation and
/// fonts; an outline entry pointing at page 2, page labels i, ii, 5, and a
/// text field on page 3.
fn make_structured(path: &Path) {
    let mut doc = Document::with_version("1.6");
    let root = doc.new_object_id();
    let node = doc.new_object_id();
    let font = doc.add_object(
        dictionary! {"Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica"},
    );
    let page = |doc: &mut Document, parent, i: u32, annots: Option<Vec<Object>>| {
        let c = doc.add_object(Stream::new(
            dictionary! {},
            format!("BT /F1 24 Tf 40 300 Td (Page {i}) Tj ET").into_bytes(),
        ));
        let mut d = dictionary! {"Type" => "Page", "Parent" => parent, "Contents" => c};
        if let Some(a) = annots {
            d.set("Annots", a);
        }
        doc.add_object(d)
    };
    let p1 = page(&mut doc, node, 1, None);
    let p2 = page(&mut doc, node, 2, None);
    let field = doc.new_object_id();
    let p3 = page(&mut doc, root, 3, Some(vec![field.into()]));
    doc.objects.insert(
        field,
        Object::Dictionary(dictionary! {
            "Type" => "Annot", "Subtype" => "Widget", "FT" => "Tx", "T" => Object::string_literal("name"),
            "Rect" => vec![10.into(), 10.into(), 200.into(), 30.into()], "P" => p3,
        }),
    );
    doc.objects.insert(
        node,
        Object::Dictionary(dictionary! {"Type" => "Pages", "Parent" => root, "Kids" => vec![p1.into(), p2.into()], "Count" => 2}),
    );
    doc.objects.insert(
        root,
        Object::Dictionary(dictionary! {
            "Type" => "Pages", "Kids" => vec![node.into(), p3.into()], "Count" => 3,
            "MediaBox" => vec![0.into(), 0.into(), 300.into(), 400.into()], "Rotate" => 90,
            "Resources" => dictionary! {"Font" => dictionary! {"F1" => font}},
        }),
    );
    let outlines = doc.new_object_id();
    let item = doc.add_object(dictionary! {
        "Title" => Object::string_literal("Second"), "Parent" => outlines,
        "Dest" => vec![p2.into(), "Fit".into()],
    });
    doc.objects.insert(
        outlines,
        Object::Dictionary(
            dictionary! {"Type" => "Outlines", "First" => item, "Last" => item, "Count" => 1},
        ),
    );
    let cat = doc.add_object(dictionary! {
        "Type" => "Catalog", "Pages" => root, "Outlines" => outlines,
        "PageLabels" => dictionary! {"Nums" => vec![0.into(), dictionary! {"S" => "r"}.into(), 2.into(), dictionary! {"S" => "D", "St" => 5}.into()]},
        "AcroForm" => dictionary! {"Fields" => vec![field.into()]},
    });
    doc.trailer.set("Root", cat);
    doc.save(path).unwrap();
}

/// `(style, start)` of each page-label range, by output page index.
fn labels(doc: &Document) -> Vec<(usize, String, i64)> {
    let Ok(tree) = doc.catalog().unwrap().get(b"PageLabels") else {
        return vec![];
    };
    let tree = match tree {
        Object::Reference(r) => doc.get_dictionary(*r).unwrap(),
        o => o.as_dict().unwrap(),
    };
    let nums = tree.get(b"Nums").unwrap().as_array().unwrap();
    nums.chunks(2)
        .map(|c| {
            let d = match &c[1] {
                Object::Reference(r) => doc.get_dictionary(*r).unwrap(),
                o => o.as_dict().unwrap(),
            };
            let style = d
                .get(b"S")
                .map(|s| String::from_utf8_lossy(s.as_name().unwrap()).to_string())
                .unwrap_or_default();
            let st = d.get(b"St").ok().and_then(|s| s.as_i64().ok()).unwrap_or(1);
            (c[0].as_i64().unwrap() as usize, style, st)
        })
        .collect()
}

fn field_names(doc: &Document) -> Vec<String> {
    let Ok(acro) = doc.catalog().unwrap().get(b"AcroForm") else {
        return vec![];
    };
    let acro = match acro {
        Object::Reference(r) => doc.get_dictionary(*r).unwrap(),
        o => o.as_dict().unwrap(),
    };
    acro.get(b"Fields")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let d = doc.get_dictionary(f.as_reference().unwrap()).unwrap();
            String::from_utf8_lossy(d.get(b"T").unwrap().as_str().unwrap()).to_string()
        })
        .collect()
}

#[tokio::test]
async fn page_tools_keep_document_structure() {
    // The default engine is ours; qpdf is used only when asked for.
    if std::env::var("DOGUBAKO_PDF_ENGINE").is_ok() {
        return;
    }
    let h = harness();
    let a = h.path("structured.pdf");
    make_structured(&a);

    // Extract 3,1: inherited attributes are made explicit, labels follow
    // the pages, the outline entry for the dropped page 2 loses its target.
    let out = h
        .run("pdf.extract_pages", json!({"input": s(&a), "pages": "3,1"}))
        .await
        .unwrap();
    let doc = Document::load(&out.artifacts[0].path).unwrap();
    let ids: Vec<_> = doc.get_pages().into_values().collect();
    assert_eq!(ids.len(), 2);
    for id in &ids {
        let p = doc.get_dictionary(*id).unwrap();
        assert_eq!(p.get(b"Rotate").unwrap().as_i64().unwrap(), 90);
        let mb: Vec<i64> = p
            .get(b"MediaBox")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o.as_i64().unwrap())
            .collect();
        assert_eq!(mb, [0, 0, 300, 400]);
        assert!(p.get(b"Resources").is_ok());
    }
    let content = |id| String::from_utf8_lossy(&doc.get_page_content(id)).to_string();
    assert!(content(ids[0]).contains("Page 3"));
    assert!(content(ids[1]).contains("Page 1"));
    assert_eq!(labels(&doc), vec![(0, "D".into(), 5), (1, "r".into(), 1)]);
    assert_eq!(field_names(&doc), ["name"]);
    let outlines = doc
        .catalog()
        .unwrap()
        .get(b"Outlines")
        .unwrap()
        .as_reference()
        .unwrap();
    let first = doc
        .get_dictionary(outlines)
        .unwrap()
        .get(b"First")
        .unwrap()
        .as_reference()
        .unwrap();
    let dest = doc
        .get_dictionary(first)
        .unwrap()
        .get(b"Dest")
        .unwrap()
        .as_array()
        .unwrap();
    assert!(matches!(dest[0], Object::Null), "{dest:?}");
    // Nothing of page 2 survives.
    let bytes = std::fs::read(&out.artifacts[0].path).unwrap();
    let all = Document::load_mem(&bytes).unwrap();
    assert!(!all.objects.values().any(|o| o.as_stream().is_ok_and(|s| {
        s.decompressed_content()
            .unwrap_or_else(|_| s.content.clone())
            .windows(6)
            .any(|w| w == b"Page 2")
    })));

    // Deleting page 3 drops the form with it.
    let out = h
        .run("pdf.delete_pages", json!({"input": s(&a), "pages": "3"}))
        .await
        .unwrap();
    let doc = Document::load(&out.artifacts[0].path).unwrap();
    assert_eq!(doc.get_pages().len(), 2);
    assert!(field_names(&doc).is_empty());
    assert_eq!(labels(&doc), vec![(0, "r".into(), 1)]);

    // A repeated page becomes its own page object with its own widgets.
    let out = h
        .run("pdf.reorder", json!({"input": s(&a), "order": "3,3"}))
        .await
        .unwrap();
    let doc = Document::load(&out.artifacts[0].path).unwrap();
    let ids: Vec<_> = doc.get_pages().into_values().collect();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1]);
    let annot = |id| {
        doc.get_dictionary(id)
            .unwrap()
            .get(b"Annots")
            .unwrap()
            .as_array()
            .unwrap()[0]
            .as_reference()
            .unwrap()
    };
    assert_ne!(annot(ids[0]), annot(ids[1]));
    assert_eq!(
        doc.get_dictionary(annot(ids[1]))
            .unwrap()
            .get(b"P")
            .unwrap()
            .as_reference()
            .unwrap(),
        ids[1]
    );

    // Merging two copies keeps both forms, with distinct field names, and
    // carries each file's page labels.
    let out = h
        .run(
            "pdf.merge",
            json!({"input": [s(&a), s(&a)], "ranges": "1-3\n3"}),
        )
        .await
        .unwrap();
    assert_eq!(out.data["pages"], 4);
    let doc = Document::load(&out.artifacts[0].path).unwrap();
    assert_eq!(doc.get_pages().len(), 4);
    assert_eq!(field_names(&doc), ["name", "name+2"]);
    assert_eq!(
        labels(&doc),
        vec![(0, "r".into(), 1), (2, "D".into(), 5), (3, "D".into(), 5)]
    );

    // Split into fixed-size parts, named like before.
    let out = h
        .run("pdf.split", json!({"input": s(&a), "every": 2}))
        .await
        .unwrap();
    let names: Vec<_> = out.artifacts.iter().map(|a| a.name.clone()).collect();
    assert_eq!(names, ["structured-p1-2.pdf", "structured-p3-3.pdf"]);

    // Rotation adds to the inherited angle.
    let out = h
        .run(
            "pdf.rotate",
            json!({"input": [s(&a)], "angle": "90", "pages": "2"}),
        )
        .await
        .unwrap();
    let doc = Document::load(&out.artifacts[0].path).unwrap();
    let rot: Vec<i64> = doc
        .get_pages()
        .into_values()
        .map(|id| {
            crate::common::inherited(&doc, id, b"Rotate")
                .unwrap()
                .as_i64()
                .unwrap()
        })
        .collect();
    assert_eq!(rot, [90, 180, 90]);
}

/// Encrypt `src` into `dst` with qpdf (test fixtures only).
fn qpdf_encrypt(src: &Path, dst: &Path, user: &str, owner: &str, extra: &[&str]) -> bool {
    if which("qpdf").is_err() {
        return false;
    }
    std::process::Command::new("qpdf")
        .arg("--allow-weak-crypto")
        .args(["--encrypt", user, owner])
        .args(extra)
        .arg("--")
        .arg(src)
        .arg(dst)
        .status()
        .unwrap()
        .success()
}

#[tokio::test]
async fn encryption_on_our_own_code() {
    if std::env::var("DOGUBAKO_PDF_ENGINE").is_ok() {
        return;
    }
    let h = harness();
    let a = h.path("a.pdf");
    make_pdf(&a, 3, None);

    // Protect: AES-256 with the chosen permissions, readable by qpdf.
    let out = h
        .run("pdf.protect", json!({"input": [s(&a)], "user_password": "reader", "owner_password": "owner", "allow": ["copy", "forms"]}))
        .await
        .unwrap();
    let locked = out.artifacts[0].path.clone();
    if which("qpdf").is_ok() {
        let show = std::process::Command::new("qpdf")
            .args(["--password=reader", "--show-encryption"])
            .arg(&locked)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&show.stdout);
        assert!(text.contains("R = 6"), "{text}");
        assert!(text.contains("extract for any purpose: allowed"), "{text}");
        assert!(
            text.contains("print high resolution: not allowed"),
            "{text}"
        );
        assert!(text.contains("modify forms: allowed"), "{text}");
        assert!(text.contains("modify other: not allowed"), "{text}");
        let check = std::process::Command::new("qpdf")
            .args(["--password=reader", "--check"])
            .arg(&locked)
            .output()
            .unwrap();
        assert!(
            check.status.success(),
            "qpdf --check: {}{}",
            String::from_utf8_lossy(&check.stdout),
            String::from_utf8_lossy(&check.stderr)
        );
    }
    // Both passwords open it; a wrong one is refused.
    for pw in ["reader", "owner"] {
        let out = h
            .run("pdf.unlock", json!({"input": [s(&locked)], "password": pw}))
            .await
            .unwrap();
        let doc = Document::load(&out.artifacts[0].path).unwrap();
        assert!(!doc.is_encrypted() && !doc.was_encrypted());
        assert_eq!(doc.get_pages().len(), 3);
    }
    let err = h
        .run(
            "pdf.unlock",
            json!({"input": [s(&locked)], "password": "nope"}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid_input");
    assert!(err.to_string().contains("incorrect"), "{err}");

    // Page tools refuse files that need a password.
    let err = h
        .run(
            "pdf.extract_pages",
            json!({"input": s(&locked), "pages": "1"}),
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("Remove a password"), "{err}");

    // Files that open without a password keep their encryption through
    // page tools that keep the document, and lose it when merged (as qpdf).
    let restricted = h.path("restricted.pdf");
    if !qpdf_encrypt(&a, &restricted, "", "owner", &["256", "--print=none"]) {
        return;
    }
    let out = h
        .run(
            "pdf.extract_pages",
            json!({"input": s(&restricted), "pages": "2-3"}),
        )
        .await
        .unwrap();
    let kept = &out.artifacts[0].path;
    let show = std::process::Command::new("qpdf")
        .arg("--show-encryption")
        .arg(kept)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&show.stdout);
    assert!(
        text.contains("print high resolution: not allowed"),
        "{text}"
    );
    assert_eq!(Document::load(kept).unwrap().get_pages().len(), 2);
    let out = h
        .run(
            "pdf.rotate",
            json!({"input": [s(&restricted)], "angle": "180"}),
        )
        .await
        .unwrap();
    let show = std::process::Command::new("qpdf")
        .arg("--show-encryption")
        .arg(&out.artifacts[0].path)
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&show.stdout).contains("R = 6"));
    let out = h
        .run("pdf.merge", json!({"input": [s(&restricted), s(&a)]}))
        .await
        .unwrap();
    let doc = Document::load(&out.artifacts[0].path).unwrap();
    assert!(!doc.was_encrypted());
    assert_eq!(doc.get_pages().len(), 6);
    // Unlock checks the password even though the file opens without one.
    let err = h
        .run(
            "pdf.unlock",
            json!({"input": [s(&restricted)], "password": "wrong"}),
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("incorrect"), "{err}");
    let out = h
        .run(
            "pdf.unlock",
            json!({"input": [s(&restricted)], "password": "owner"}),
        )
        .await
        .unwrap();
    assert!(!Document::load(&out.artifacts[0].path)
        .unwrap()
        .was_encrypted());

    // Older RC4 encryption opens too.
    let rc4 = h.path("rc4.pdf");
    assert!(qpdf_encrypt(&a, &rc4, "u", "o", &["128", "--use-aes=n"]));
    let out = h
        .run("pdf.unlock", json!({"input": [s(&rc4)], "password": "u"}))
        .await
        .unwrap();
    let text = text_of(&h, &out.artifacts[0].path);
    assert!(text.contains("Page 2"), "{text}");
}

#[tokio::test]
async fn repair_recovers_damaged_files() {
    if std::env::var("DOGUBAKO_PDF_ENGINE").is_ok() {
        return;
    }
    let h = harness();
    let a = h.path("a.pdf");
    make_pdf(&a, 4, None);
    let good = std::fs::read(&a).unwrap();
    let sx = good.windows(9).rposition(|w| w == b"startxref").unwrap();
    let header_end = good.iter().position(|b| *b == b'\n').unwrap() + 1;
    let xref = good.windows(4).rposition(|w| w == b"xref").unwrap();
    let damaged: Vec<(&str, Vec<u8>, &str)> = vec![
        // Bytes inserted after the header shift every offset.
        (
            "shifted",
            [
                &good[..header_end],
                &[b'%'; 300][..],
                b"\n",
                &good[header_end..],
            ]
            .concat(),
            "rebuilt",
        ),
        // A startxref that points nowhere.
        (
            "startxref",
            [&good[..sx], b"startxref\n7\n%%EOF\n"].concat(),
            "cross-reference",
        ),
        // Cut off before the cross-reference table and trailer.
        ("cut", good[..xref - 25].to_vec(), "cut off"),
    ];
    for (name, bytes, note) in damaged {
        let p = h.path(&format!("{name}.pdf"));
        std::fs::write(&p, bytes).unwrap();
        let out = h
            .run("pdf.repair", json!({"input": [s(&p)]}))
            .await
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(pages(&out.artifacts[0].path), 4, "{name}");
        assert!(
            out.warnings.iter().any(|w| w.contains(note)),
            "{name}: {:?}",
            out.warnings
        );
        assert!(
            out.data["files"][0]["warnings"].as_u64().unwrap() >= 1,
            "{name}"
        );
        if which("qpdf").is_ok() {
            let st = std::process::Command::new("qpdf")
                .arg("--check")
                .arg(&out.artifacts[0].path)
                .output()
                .unwrap();
            assert!(
                st.status.success(),
                "{name}: {}",
                String::from_utf8_lossy(&st.stdout)
            );
        }
    }
    // A healthy file passes through without notes; junk is refused.
    let out = h
        .run("pdf.repair", json!({"input": [s(&a)]}))
        .await
        .unwrap();
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    let junk = h.path("junk.pdf");
    std::fs::write(&junk, b"not a pdf at all").unwrap();
    let err = h
        .run("pdf.repair", json!({"input": [s(&junk)]}))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid_input");
}

/// qpdf's verdict on a linearized file, when qpdf is installed.
fn qpdf_linearization_ok(p: &Path) -> Option<(bool, String)> {
    which("qpdf").ok()?;
    let out = std::process::Command::new("qpdf")
        .arg("--check-linearization")
        .arg(p)
        .output()
        .unwrap();
    let text =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    Some((
        out.status.success() && text.contains("no linearization errors"),
        text,
    ))
}

#[tokio::test]
async fn linearize_on_our_own_code() {
    if std::env::var("DOGUBAKO_PDF_ENGINE").is_ok() {
        return;
    }
    let h = harness();
    let structured = h.path("structured.pdf");
    make_structured(&structured);
    let plain = h.path("plain.pdf");
    make_pdf(&plain, 5, Some("BIG TEXT"));
    let one = h.path("one.pdf");
    make_pdf(&one, 1, None);
    for src in [&structured, &plain, &one] {
        let out = h
            .run("pdf.linearize", json!({"input": [s(src)]}))
            .await
            .unwrap();
        let path = &out.artifacts[0].path;
        let bytes = std::fs::read(path).unwrap();
        assert!(bytes[..200].windows(11).any(|w| w == b"/Linearized"));
        assert_eq!(pages(path), pages(src));
        if let Some((ok, text)) = qpdf_linearization_ok(path) {
            assert!(ok, "{}: {text}", src.display());
        }
    }
    // Structure survives: labels, outline, field, inherited rotation.
    let out = h
        .run("pdf.linearize", json!({"input": [s(&structured)]}))
        .await
        .unwrap();
    let before = Document::load(&structured).unwrap();
    let after = Document::load(&out.artifacts[0].path).unwrap();
    assert_eq!(labels(&after), labels(&before));
    assert_eq!(after.get_toc().unwrap().toc.len(), 1);
    let fields = after
        .catalog()
        .unwrap()
        .get(b"AcroForm")
        .and_then(|a| match a {
            Object::Reference(r) => after.get_dictionary(*r),
            o => o.as_dict(),
        })
        .unwrap()
        .get(b"Fields")
        .unwrap()
        .as_array()
        .unwrap()
        .len();
    assert_eq!(fields, 1);
    for (_, id) in after.get_pages() {
        let page = after.get_dictionary(id).unwrap();
        assert_eq!(page.get(b"Rotate").unwrap().as_i64().unwrap(), 90);
        assert!(page.has(b"MediaBox") && page.has(b"Resources"));
    }
    // Files that open without a password stay encrypted; locked ones are refused.
    let owner_only = h.path("owner-only.pdf");
    if qpdf_encrypt(&plain, &owner_only, "", "owner", &["256", "--print=none"]) {
        let out = h
            .run("pdf.linearize", json!({"input": [s(&owner_only)]}))
            .await
            .unwrap();
        let bytes = std::fs::read(&out.artifacts[0].path).unwrap();
        assert!(bytes.windows(8).any(|w| w == b"/Encrypt"));
        assert_eq!(pages(&out.artifacts[0].path), 5);
        let (ok, text) = qpdf_linearization_ok(&out.artifacts[0].path).unwrap();
        assert!(ok, "{text}");
        let locked = h.path("locked.pdf");
        assert!(qpdf_encrypt(&plain, &locked, "user", "owner", &["256"]));
        let err = h
            .run("pdf.linearize", json!({"input": [s(&locked)]}))
            .await
            .unwrap_err();
        assert_eq!(err.code(), "invalid_input");
    }
}

#[tokio::test]
async fn appearances_and_flattening_on_our_own_code() {
    if std::env::var("DOGUBAKO_PDF_ENGINE").is_ok() {
        return;
    }
    let h = harness();
    let src = h.path("structured.pdf");
    make_structured(&src);
    // Add a link (no appearance: flattening keeps it) to page 3.
    let mut doc = Document::load(&src).unwrap();
    let p3 = doc.get_pages()[&3];
    let link = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Link",
        "Rect" => vec![0.into(), 0.into(), 50.into(), 50.into()],
    });
    let p = doc.get_dictionary_mut(p3).unwrap();
    let mut annots = p.get(b"Annots").unwrap().as_array().unwrap().clone();
    annots.push(link.into());
    p.set("Annots", annots);
    doc.save(&src).unwrap();

    // Filling generates the appearance; it is drawn with the value.
    let out = h
        .run(
            "pdf.form_fill",
            json!({"input": s(&src), "values": {"name": "Ada (Countess)"}}),
        )
        .await
        .unwrap();
    let filled = Document::load(&out.artifacts[0].path).unwrap();
    let form = filled.catalog().unwrap().get(b"AcroForm").unwrap();
    let form = match form {
        Object::Reference(r) => filled.get_dictionary(*r).unwrap(),
        o => o.as_dict().unwrap(),
    };
    assert!(!form.has(b"NeedAppearances"));
    let widget = filled.get_page_annotations(filled.get_pages()[&3]).unwrap();
    let ap = widget
        .iter()
        .find(|a| a.get(b"Subtype").unwrap().as_name().unwrap() == b"Widget")
        .unwrap()
        .get(b"AP")
        .unwrap()
        .as_dict()
        .unwrap()
        .get(b"N")
        .unwrap()
        .as_reference()
        .unwrap();
    let ap = filled.get_object(ap).unwrap().as_stream().unwrap();
    let text = String::from_utf8_lossy(&ap.decompressed_content().unwrap()).to_string();
    assert!(text.contains("(Ada \\(Countess\\)) Tj"), "{text}");

    // Flattening draws it into the page, drops the widget and the form, keeps the link.
    let out = h
        .run("pdf.flatten", json!({"input": [s(&out.artifacts[0].path)]}))
        .await
        .unwrap();
    let flat = Document::load(&out.artifacts[0].path).unwrap();
    assert!(flat.catalog().unwrap().get(b"AcroForm").is_err());
    let page = flat.get_pages()[&3];
    let annots = flat.get_page_annotations(page).unwrap();
    assert_eq!(annots.len(), 1);
    assert_eq!(
        annots[0].get(b"Subtype").unwrap().as_name().unwrap(),
        b"Link"
    );
    let content = String::from_utf8_lossy(&flat.get_page_content(page)).to_string();
    assert!(content.contains("/Fxo1 Do"), "{content}");
    assert_eq!(pages(&out.artifacts[0].path), 3);
    if h.available("pdf.extract_text") {
        assert!(text_of(&h, &out.artifacts[0].path).contains("Countess"));
    }
}

#[tokio::test]
async fn a_page_placed_twice_gets_its_own_form_fields() {
    if std::env::var("DOGUBAKO_PDF_ENGINE").is_ok() {
        return;
    }
    let h = harness();
    let src = h.path("structured.pdf");
    make_structured(&src);
    let out = h
        .run("pdf.reorder", json!({"input": [s(&src)], "order": "3,3"}))
        .await
        .unwrap();
    let doc = Document::load(&out.artifacts[0].path).unwrap();
    let fields = crate::forms::collect_fields(&doc);
    let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["name", "name+2"]);
    if which("qpdf").is_ok() {
        let st = std::process::Command::new("qpdf")
            .arg("--check")
            .arg(&out.artifacts[0].path)
            .output()
            .unwrap();
        assert!(st.status.success());
    }
}

/// Markdown to PDF runs on our converter and Typst, with no external engine;
/// HTML blocks are typeset, inlined images embedded, and files never read.
#[tokio::test]
async fn markup_to_pdf_in_process() {
    let h = harness();
    let secret = h.write("secret.typ", b"TOPSECRETVALUE");
    let dot = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgYGAAAAAEAAH2FzhVAAAAAElFTkSuQmCC";
    let md = format!(
        "---\ntitle: Field Notes\n---\n\n<h2 align=\"center\">From HTML</h2>\n\n# Heading\n\nBody with $x^2$ and a note.[^1]\n\n| Tool | Id |\n|---|---|\n| Merge | `pdf.merge_and_more_words` |\n\n![dot]({dot})\n\n![secret]({})\n\n[^1]: The note.\n",
        secret.display()
    );
    let out = h
        .run("pdf.markup_to_pdf", json!({"text": md}))
        .await
        .unwrap();
    let pdf = &out.artifacts[0].path;
    let text = text_of(&h, pdf);
    for want in [
        "Field Notes",
        "From HTML",
        "Heading",
        "Body with",
        "The note",
        "Merge",
    ] {
        assert!(text.contains(want), "{want} in {text}");
    }
    assert!(!text.contains("TOPSECRET"));
    let doc = Document::load(pdf).unwrap();
    let images = doc
        .objects
        .values()
        .filter(|o| {
            o.as_stream().is_ok_and(|s| {
                s.dict
                    .get(b"Subtype")
                    .and_then(|v| v.as_name())
                    .is_ok_and(|n| n == b"Image")
            })
        })
        .count();
    assert_eq!(images, 1, "the inlined image only");
}

/// Word, OpenDocument and EPUB files are read in-process: to Markdown and typeset to PDF.
#[tokio::test]
async fn office_documents_read_in_process() {
    if std::env::var("DOGUBAKO_MARKUP_ENGINE").is_ok() {
        return;
    }
    let h = harness();
    let src =
        "# Notes\n\nSome *text*, $x^{2}$ and a [link](https://example.com).\n\n1. one\n2. two\n";
    for ext in ["docx", "odt", "epub"] {
        let out = h
            .run("pdf.convert_markup", json!({"text": src, "to": ext}))
            .await
            .unwrap();
        let file = h.path(&format!("notes.{ext}"));
        std::fs::copy(&out.artifacts[0].path, &file).unwrap();
        let md = h
            .run(
                "pdf.convert_markup",
                json!({"input": [s(&file)], "to": "markdown"}),
            )
            .await
            .unwrap();
        let text = std::fs::read_to_string(&md.artifacts[0].path).unwrap();
        // EPUB carries a title (the file name) that comes back as metadata.
        assert!(text.ends_with(src), "{ext}: {text}");
        #[cfg(not(target_os = "wasi"))]
        {
            let pdf = h
                .run("pdf.markup_to_pdf", json!({"input": [s(&file)]}))
                .await
                .unwrap();
            let text = text_of(&h, &pdf.artifacts[0].path);
            assert!(text.contains("Some text"), "{ext}: {text}");
        }
    }
}

/// Hostile nesting is flattened by the readers, so no writer can exhaust a
/// worker's stack (a stack overflow would take the whole process down).
#[tokio::test]
async fn deeply_nested_markup_cannot_overflow_the_stack() {
    let h = harness();
    let n = 5_000;
    let html = h.write(
        "deep.html",
        format!("{}x{}", "<div><b>".repeat(n), "</b></div>".repeat(n)).as_bytes(),
    );
    let md = h.write("deep.md", format!("{}x\n", "> - ".repeat(n)).as_bytes());
    for input in [&html, &md] {
        for to in ["html", "markdown", "latex", "typst", "docx", "odt", "epub"] {
            let out = h
                .run("pdf.convert_markup", json!({"input": [s(input)], "to": to}))
                .await;
            assert!(out.is_ok(), "{} to {to}: {:?}", input.display(), out.err());
        }
        #[cfg(not(target_os = "wasi"))]
        let _ = h
            .run("pdf.markup_to_pdf", json!({"input": [s(input)]}))
            .await;
    }
}
