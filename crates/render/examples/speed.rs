// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Not a port.

//! Measures how long the pages of a file take.
//!
//! `speed <file> <pages> <scale> <times>`: for each of the first pages, in
//! milliseconds, the least of so many times: loading the page and parsing its
//! content, and drawing it on white with `FPDF_ANNOT | FPDF_NO_NATIVETEXT`.
//! The document stays open, so its fonts are loaded and the glyphs are in the
//! cache from the second time on; the first time is given too.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::Instant;

use fpdf_render::{DocRenderData, PageRenderOptions, render_flags, render_page_bitmap};
use fxcrt::ByteString;
use fxcrt::stream::FileAccessStream;
use fxge::FontMgr;
use fxge::dib::{DIBitmap, DibFormat};
use page::docpagedata::DocPageData;
use page::page::Page;
use parser::Document;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [file, pages, scale, times] = &args[..] else {
        eprintln!("speed <file> <pages> <scale> <times>");
        return;
    };
    let pages: i32 = pages.parse().expect("a number of pages");
    let scale: f32 = scale.parse().expect("a scale");
    let times: usize = times.parse().expect("a number of times");

    let page_data = DocPageData::with_font_mgr(Rc::new(FontMgr::with_system_fonts(None)));
    let doc = Document::new(Some(DocRenderData::new()), Some(page_data));
    let stream = FileAccessStream::create_from_filename(Path::new(file)).expect("a file");
    doc.load_doc(Rc::new(stream), &ByteString::new())
        .expect("a document");
    let options = PageRenderOptions::with_flags(render_flags::ANNOT | render_flags::NO_NATIVETEXT);

    for index in 0..pages.min(doc.get_page_count()) {
        let mut first = None;
        let mut least = [f64::MAX; 2];
        for _ in 0..times {
            let start = Instant::now();
            let Some(mut page) = Page::load(&doc, index) else {
                break;
            };
            page.parse_content();
            let parse = start.elapsed().as_secs_f64() * 1000.0;

            let width = (page.get_page_width() * scale).ceil() as i32;
            let height = (page.get_page_height() * scale).ceil() as i32;
            let Some(mut bitmap) = DIBitmap::with_size(width, height, DibFormat::Bgrx) else {
                break;
            };
            bitmap.clear(0xffff_ffff);
            let bitmap = Rc::new(RefCell::new(bitmap));
            let start = Instant::now();
            let _ = render_page_bitmap(&page, &bitmap, 0, 0, width, height, 0, &options);
            let render = start.elapsed().as_secs_f64() * 1000.0;

            first.get_or_insert(parse + render);
            least = [least[0].min(parse), least[1].min(render)];
        }
        if let Some(first) = first {
            println!(
                "{index} parse {:.2} render {:.2} first {first:.2}",
                least[0], least[1]
            );
        }
    }
}
