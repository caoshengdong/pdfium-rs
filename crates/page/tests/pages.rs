// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: fpdfsdk/fpdf_edit_embeddertest.cpp,
// fpdfsdk/fpdf_transformpage_embeddertest.cpp

//! Pages of files, read whole: those of PDFium's embedder tests that only
//! look at page objects, and pages that are damaged.

use std::path::PathBuf;
use std::rc::Rc;

use fpdf_page::docpagedata::DocPageData;
use fpdf_page::page::Page;
use fpdf_page::pageobject::PageObject;
use fpdf_page::textstate::TextRenderingMode;
use fxcrt::FloatRect;
use fxcrt::stream::ReadOnlySpanStream;
use parser::{Dictionary, Document, Object};

fn read(file: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/resources")
        .join(file);
    std::fs::read(path).unwrap()
}

fn open(data: Vec<u8>) -> Option<Rc<Document>> {
    let doc = Document::new(None, Some(DocPageData::new()));
    let stream = Rc::new(ReadOnlySpanStream::new(data));
    doc.load_doc(stream, &"".into()).ok()?;
    Some(doc)
}

/// `OpenDocument` and `LoadScopedPage`
fn load(file: &str, index: i32) -> Page {
    let mut page = Page::load(&open(read(file)).unwrap(), index).unwrap();
    page.parse_content();
    page
}

/// A mark of an object: its name and its parameters.
fn mark(object: &PageObject, index: usize) -> (String, Option<Rc<Dictionary>>) {
    let item = object.get_content_marks().get_item(index).unwrap();
    (item.get_name().to_string(), item.get_param())
}

#[test]
fn get_marked_content_id() {
    let page = load("tagged_marked_content.pdf", 0);
    assert_eq!(page.get_page_object_count(), 4);
    for (i, object) in page.page_objects().iter().enumerate() {
        assert!(object.is_text());
        let id = object.get_content_marks().get_marked_content_id();
        assert_eq!(id, i as i32);
    }
}

/// `CheckMarkCounts`
fn check_mark_counts(page: &Page) {
    assert_eq!(page.get_page_object_count(), 19);
    let mut counts = [0; 4];
    for (i, object) in page.page_objects().iter().enumerate() {
        for j in 0..object.get_content_marks().count_items() {
            let (name, params) = mark(object, j);
            let single_param = |name: &str| {
                let params = params.as_ref().unwrap().entries();
                assert_eq!(params.len(), 1);
                assert_eq!(params[0].0, name);
                params[0].1.clone()
            };
            match name.as_str() {
                "Prime" => counts[0] += 1,
                "Square" => {
                    counts[1] += 1;
                    let factor = single_param("Factor");
                    assert!(factor.is_number());
                    assert_eq!(factor.get_integer().pow(2), 1 + i as i32);
                }
                "GreaterThanTen" => counts[2] += 1,
                "Bounds" => {
                    counts[3] += 1;
                    let position = single_param("Position");
                    assert!(position.is_string());
                    let position = position.get_string();
                    match i {
                        0 => assert_eq!(position, "First"),
                        18 => assert!(position == "Last" || position == "End"),
                        _ => panic!("bounds at {i}"),
                    }
                }
                _ => panic!("mark {name}"),
            }
        }
    }
    assert_eq!(counts, [8, 4, 9, 1]);
}

#[test]
fn read_marked_objects() {
    check_mark_counts(&load("text_in_page_marked.pdf", 0));
}

#[test]
fn read_marked_objects_indirect_dict() {
    check_mark_counts(&load("text_in_page_marked_indirect.pdf", 0));
}

#[test]
fn mark_get_params() {
    // MarkGetName, MarkGetParamKey, MarkGetIntParam, MarkGetFloatParam and
    // MarkGetStringParam
    let page = load("text_in_page_marked.pdf", 0);
    let (name, params) = mark(&page.page_objects()[18], 1);
    assert_eq!(name, "Bounds");
    assert_eq!(params.unwrap().get_byte_string_for("Position"), "Last");
    let (_, params) = mark(&page.page_objects()[8], 0);
    let params = params.unwrap();
    assert_eq!(params.get_integer_for("Factor"), 3);
    assert_eq!(params.get_float_for("Factor"), 3.0);
    assert!(!params.key_exist("ParamThatDoesNotExist"));
}

#[test]
fn traverse_marked_content_id() {
    let page = load("marked_content_id.pdf", 0);
    let [first, second] = page.page_objects() else {
        panic!("two objects");
    };
    assert_eq!(first.get_content_marks().count_items(), 1);
    let (name, params) = mark(first, 0);
    assert_eq!(name, "Artifact");
    let params = params.unwrap().entries();
    assert_eq!(params.len(), 2);
    assert_eq!(params[0].0, "BBox");
    assert!(params[0].1.is_array());
    assert_eq!(params[1].0, "Type");
    assert!(params[1].1.is_name());

    assert!(second.is_image());
    assert_eq!(second.get_content_marks().count_items(), 2);
    let (name, params) = mark(second, 0);
    assert_eq!(name, "Figure");
    let params = params.unwrap().entries();
    assert_eq!(params.len(), 1);
    assert_eq!(params[0].0, "MCID");
    assert!(params[0].1.is_number());
    assert_eq!(params[0].1.get_integer(), 0);
    let (name, params) = mark(second, 1);
    assert_eq!(name, "ClipSpan");
    assert!(params.is_none());
}

#[test]
fn get_content_stream() {
    let page = load("split_streams.pdf", 0);
    let streams: Vec<_> = page
        .page_objects()
        .iter()
        .map(|object| object.get_content_stream())
        .collect();
    let expected = [vec![0; 15], vec![1; 3], vec![2]].concat();
    assert_eq!(streams, expected);
}

#[test]
fn get_text_render_mode() {
    let page = load("text_render_mode.pdf", 0);
    let modes: Vec<_> = page
        .page_objects()
        .iter()
        .map(|object| object.as_text().unwrap().get_text_render_mode())
        .collect();
    assert_eq!(modes, [TextRenderingMode::Fill, TextRenderingMode::Stroke]);
}

#[test]
fn form_get_objects() {
    let page = load("form_object.pdf", 0);
    assert_eq!(page.get_page_object_count(), 1);
    let form = page.page_objects()[0].as_form().unwrap().form();
    let tops: Vec<_> = form
        .page_objects()
        .iter()
        .map(|object| object.get_rect().top as i32)
        .collect();
    assert_eq!(tops, [271, 221]);
    assert!(form.get_page_object_by_index(2).is_none());
}

#[test]
fn normalize_negative_rotation() {
    // The document has a rotation of -90 degrees.
    assert_eq!(load("bug_713197.pdf", 0).get_page_rotation(), 3);
}

#[test]
fn images() {
    // GetImageMatrix, GetImageFilters and GetImagePixelSize
    let page = load("embedded_images.pdf", 0);
    assert_eq!(page.get_page_object_count(), 39);
    assert!(!page.page_objects()[32].is_image());
    let image = |i: usize| page.page_objects()[i].as_image().unwrap();
    for (i, [a, d, e, f]) in [
        (33, [53.0, 43.0, 72.0, 646.51]),
        (34, [70.0, 51.0, 216.0, 646.51]),
        (35, [69.0, 51.0, 360.0, 646.51]),
        (36, [59.0, 45.0, 72.0, 553.51]),
        (37, [55.94, 46.95, 216.0, 552.51]),
        (38, [70.529, 43.15, 360.0, 553.36]),
    ] {
        let matrix = *image(i).matrix();
        assert_eq!((matrix.b, matrix.c), (0.0, 0.0));
        for (value, expected) in [(matrix.a, a), (matrix.d, d), (matrix.e, e), (matrix.f, f)] {
            assert!((value - expected).abs() < 1e-4, "{matrix:?} at {i}");
        }
    }

    let filter = |i: usize| {
        let stream = image(i).get_image().unwrap().get_stream();
        stream.get_dict().get_direct_object_for("Filter").unwrap()
    };
    assert_eq!(filter(33).get_string(), "FlateDecode");
    let Object::Array(filters) = filter(38) else {
        panic!("not an array");
    };
    assert_eq!(filters.size(), 2);
    assert_eq!(filters.get_byte_string_at(0), "ASCIIHexDecode");
    assert_eq!(filters.get_byte_string_at(1), "DCTDecode");

    let size = |i: usize| {
        let image = image(i).get_image().unwrap();
        (image.get_pixel_width(), image.get_pixel_height())
    };
    assert_eq!(size(35), (92, 68));
    assert_eq!(size(37), (126, 106));
}

#[test]
fn get_bounding_boxes() {
    // `FPDFPage_GetMediaBox` and the others give the numbers as they are in
    // the file. `Page::get_box` puts them in order.
    let page = load("cropped_text.pdf", 1);
    let check = |name, [left, bottom, right, top]: [f32; 4]| {
        assert_eq!(page.get_box(name), FloatRect::new(left, bottom, right, top));
    };
    check("MediaBox", [-50.0, -50.0, 200.0, 200.0]);
    check("CropBox", [50.0, 50.0, 150.0, 150.0]);
    check("BleedBox", [0.0, 10.0, 150.0, 145.0]);
    check("TrimBox", [25.0, 30.0, 140.0, 145.0]);
    check("ArtBox", [50.0, 60.0, 135.0, 140.0]);
    assert_eq!(page.get_page_width(), 100.0);

    let page = load("cropped_text.pdf", 3);
    let array = page.get_dict().get_array_for("CropBox").unwrap();
    assert_eq!(
        [0, 1, 2, 3].map(|i| array.get_float_at(i)),
        [150.0, 150.0, 60.0, 60.0]
    );
    assert_eq!(
        page.get_box("CropBox"),
        FloatRect::new(60.0, 60.0, 150.0, 150.0)
    );
}

/// Ported from the display list of PDFium's drawing test: the colours in
/// testing/resources/drawing/colorspace_initial_color_expected.pdf.0.dump.txt
#[test]
fn colorspace_initial_color() {
    let page = load("colorspace_initial_color.pdf", 0);
    let argb: Vec<_> = page
        .page_objects()
        .iter()
        .map(|object| {
            let colors = object.color_state();
            let color = match object.as_path() {
                Some(path) if path.stroke() => colors.get_stroke_color_ref(),
                _ => colors.get_fill_color_ref(),
            };
            let [red, green, blue, _] = color.to_le_bytes();
            u32::from_be_bytes([0, red, green, blue])
        })
        .collect();
    let expected = [
        0xff0000, 0x000000, 0x000000, 0x231f20, 0x000000, 0x0000ff, 0x008080, 0xe6801a,
    ];
    assert_eq!(argb[0], 0xcccccc);
    assert_eq!(argb[1..9], expected);
    assert_eq!(argb[9..17], expected);
    assert_eq!(argb[17], 0x000000);
    // The last two have a pattern colour space without a pattern.
    assert_eq!(argb.len(), 20);
}

/// Loads and parses all pages, and asks for what the renderer wants.
fn exercise(data: Vec<u8>) {
    let Some(doc) = open(data) else {
        return;
    };
    for i in 0..doc.get_page_count().min(5) {
        let Some(mut page) = Page::load(&doc, i) else {
            continue;
        };
        page.parse_content();
        let _ = page.get_display_matrix();
        walk(page.page_objects(), &mut 10_000);
    }
}

fn walk(objects: &[Rc<PageObject>], budget: &mut u32) {
    for object in objects {
        if *budget == 0 {
            return;
        }
        *budget -= 1;
        for color in [
            object.color_state().get_fill_color(),
            object.color_state().get_stroke_color(),
        ] {
            if let Some(tiling) = color
                .filter(|color| color.is_pattern())
                .and_then(|color| color.get_pattern())
                .and_then(|pattern| pattern.as_tiling_pattern().cloned())
                && let Some(form) = tiling.load(object)
            {
                let _ = form.calc_bounding_box();
            }
        }
        match &**object {
            PageObject::Text(text) => {
                for i in 0..text.count_items() {
                    let _ = text.get_item_info(i);
                }
                for i in 0..text.count_words().min(20) {
                    let _ = text.get_word_string(i);
                }
            }
            PageObject::Form(form) => walk(form.form().page_objects(), budget),
            _ => {}
        }
    }
}

/// Bytes that are changed, taken out or cut off must not make anything
/// panic or go on without an end.
#[test]
fn damaged_files() {
    let mut seed = 0x9e37_79b9_u32;
    let mut random = |limit: usize| {
        // xorshift32
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize % limit.max(1)
    };
    let tokens: [&[u8]; 14] = [
        b"-1",
        b"99999999999",
        b"<<",
        b"]",
        b" q ",
        b" Do ",
        b"(",
        b"/",
        b" BI ",
        b" ID ",
        b" BT ",
        b" 7 Tr ",
        b" W ",
        b"0 R",
    ];
    for file in [
        "colorspace_initial_color.pdf",
        "cropped_text.pdf",
        "form_object.pdf",
        "marked_content_id.pdf",
        "split_streams.pdf",
        "text_in_page_marked_indirect.pdf",
        "text_render_mode.pdf",
    ] {
        let original = read(file);
        exercise(original.clone());
        for round in 0..60 {
            let mut data = original.clone();
            for _ in 0..1 + round % 8 {
                let at = random(data.len());
                match random(5) {
                    0 => data[at] = random(256) as u8,
                    1 => data[at] ^= 1 << random(8),
                    2 => {
                        let end = (at + random(40)).min(data.len());
                        data.drain(at..end);
                    }
                    3 => {
                        let token = tokens[random(tokens.len())];
                        let end = (at + token.len()).min(data.len());
                        data.splice(at..end, token.iter().copied());
                    }
                    _ => {
                        let end = (at + random(60)).min(data.len());
                        let copy = data[at..end].to_vec();
                        let to = random(data.len());
                        data.splice(to..to, copy);
                    }
                }
            }
            exercise(data);
        }
    }
}
