// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! The appearances that fields and annotations without one are given. The
//! PDFs of tests/resources were generated; what is expected of them, in
//! the .txt files, was made by the real PDFium (`FPDFAnnot_GetRect` and
//! `FPDFAnnot_GetAP` after drawing the page).

use std::path::Path;
use std::rc::Rc;

use fpdfdoc::annot_list::AnnotList;
use fxcrt::ByteString;
use fxcrt::stream::FileAccessStream;
use page::docpagedata::DocPageData;
use parser::{Document, Object};

#[track_caller]
fn check(name: &str) {
    let resources = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/resources");
    let expected = std::fs::read_to_string(resources.join(format!("{name}.txt"))).unwrap();
    let stream =
        FileAccessStream::create_from_filename(resources.join(format!("{name}.pdf"))).unwrap();
    let document = Document::new(None, Some(DocPageData::new()));
    document
        .load_doc(Rc::new(stream), &ByteString::new())
        .unwrap();
    let page_dict = document.get_page_dictionary(0).unwrap();
    let list = AnnotList::new(&document, &page_dict, 612.0);
    assert!(list.count() >= expected.lines().count());

    let annots = page_dict.get_array_for("Annots").unwrap();
    assert_eq!(annots.size(), expected.lines().count());
    for (index, line) in expected.lines().enumerate() {
        let Some(Object::Dictionary(annot)) = annots.get_direct_object_at(index) else {
            panic!("{name} {index}: no annotation");
        };
        let mut parts = line.splitn(6, ' ').skip(1);

        let rect = annot.get_rect_for("Rect");
        for value in [rect.left, rect.bottom, rect.right, rect.top] {
            let expected: f32 = parts.next().unwrap().parse().unwrap();
            assert_eq!(value, expected, "{name} {index}");
        }

        let content = annot
            .get_dict_for("AP")
            .and_then(|appearances| appearances.get_stream_for("N"))
            .map(|stream| Object::from(stream).get_unicode_text())
            .unwrap_or_default();
        let content: String = content
            .encode_utf16()
            .map(|unit| match unit {
                0x0A => "\\n".to_owned(),
                0x20..0x7F if unit != 0x5C => char::from(unit as u8).to_string(),
                _ => format!("\\u{unit:04x}"),
            })
            .collect();
        assert_eq!(content, parts.next().unwrap(), "{name} {index}");
    }
}

#[test]
fn fields() {
    check("fields");
    check("fields_2");
}

#[test]
fn markup() {
    check("markup");
    check("markup_2");
}
