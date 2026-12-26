// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Prints the normal appearance of each annotation of some files, after
//! those that have none were given one:
//!
//! ```text
//! appearances <file.pdf>...
//! ```
//!
//! A line is `<page>.<annotation> <left> <bottom> <right> <top> <content>`.
//! PDFium gives the same with `FPDFAnnot_GetRect` and `FPDFAnnot_GetAP`,
//! once it has drawn the page.

use std::error::Error;
use std::rc::Rc;

use fpdfdoc::annot_list::AnnotList;
use fxcrt::ByteString;
use fxcrt::stream::FileAccessStream;
use fxge::FontMgr;
use page::docpagedata::DocPageData;
use page::page::Page;
use parser::{Document, Object};

fn print_file(path: &str) -> Result<(), Box<dyn Error>> {
    let page_data = DocPageData::with_font_mgr(Rc::new(FontMgr::with_system_fonts(None)));
    let document = Document::new(None, Some(page_data));
    let stream = FileAccessStream::create_from_filename(path)?;
    document
        .load_doc(Rc::new(stream), &ByteString::new())
        .map_err(|error| format!("{error:?}"))?;
    for index in 0..document.get_page_count() {
        let Some(page_dict) = document.get_page_dictionary(index) else {
            continue;
        };
        let page = Page::new(&document, Rc::clone(&page_dict)).ok_or("no page")?;
        let _annots = AnnotList::new(&document, &page_dict, page.get_page_width());
        let Some(annots) = page_dict.get_array_for("Annots") else {
            continue;
        };
        for i in 0..annots.size() {
            let Some(Object::Dictionary(annot)) = annots.get_direct_object_at(i) else {
                continue;
            };
            let rect = annot.get_rect_for("Rect");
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
            println!(
                "{index}.{i} {} {} {} {} {content}",
                rect.left, rect.bottom, rect.right, rect.top
            );
        }
    }
    Ok(())
}

fn main() {
    for path in std::env::args().skip(1) {
        if let Err(error) = print_file(&path) {
            println!("{path}: {error}");
        }
    }
}
