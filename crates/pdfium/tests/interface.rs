// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Not a port. The files are from PDFium's testing/resources.

use std::path::PathBuf;

use pdfium_rs::{Document, Error, FindOptions, Image, Point, RenderOptions, Rotation, Target};

fn path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/resources")
        .join(name)
}

fn open(name: &str) -> Document {
    Document::open(path(name)).unwrap()
}

fn pixel(image: &Image, x: usize, y: usize) -> [u8; 4] {
    let start = (y * image.width + x) * 4;
    image.pixels[start..start + 4].try_into().unwrap()
}

/// The box around the pixels that are not `background`: left, top, right, bottom.
fn drawn(image: &Image, background: [u8; 4]) -> Option<[usize; 4]> {
    let mut found: Option<[usize; 4]> = None;
    for y in 0..image.height {
        for x in 0..image.width {
            if pixel(image, x, y) != background {
                let [l, t, r, b] = found.unwrap_or([x, y, x, y]);
                found = Some([l.min(x), t.min(y), r.max(x), b.max(y)]);
            }
        }
    }
    found
}

#[test]
fn opens_a_file() {
    let document = open("hello_world.pdf");
    assert_eq!(document.page_count(), 1);
    assert_eq!(document.page_size(0), Some((200.0, 200.0)));
    assert_eq!(document.page_size(1), None);
    assert!(document.page(1).is_none());
    assert!(document.page(usize::MAX).is_none());
    assert_eq!(document.title(), "");
    assert_eq!(document.page_label(0), None);

    let data = std::fs::read(path("hello_world.pdf")).unwrap();
    assert_eq!(Document::from_bytes(data, "").unwrap().page_count(), 1);
}

#[test]
fn says_why_a_file_does_not_open() {
    assert!(matches!(
        Document::open(path("missing.pdf")),
        Err(Error::Io(_))
    ));
    assert!(matches!(
        Document::from_bytes(b"no PDF", ""),
        Err(Error::Format)
    ));
    let locked = path("encrypted_hello_world_r6.pdf");
    assert!(matches!(Document::open(&locked), Err(Error::Password)));
    assert!(matches!(
        Document::open_with_password(&locked, "wrong"),
        Err(Error::Password)
    ));
    // PDFium's own tests have the same passwords.
    for password in ["âge", "hôtel"] {
        let document = Document::open_with_password(&locked, password).unwrap();
        assert_eq!(document.page_count(), 1, "{password}");
    }
}

#[test]
fn reads_and_searches_text() {
    let document = open("hello_world.pdf");
    let text = document.page(0).unwrap().text();
    assert_eq!(text.all(), "Hello, world!\r\nGoodbye, world!");
    assert_eq!(text.char_count(), 30);
    assert_eq!(text.range(7, 5), "world");

    let found = text.search("WORLD", FindOptions::default());
    assert_eq!(
        found.iter().map(|m| (m.start, m.count)).collect::<Vec<_>>(),
        [(7, 5), (24, 5)]
    );
    // The file draws its second line above the first; y goes up.
    assert_eq!(found[0].rects.len(), 1);
    assert!(found[1].rects[0].bottom > found[0].rects[0].top);
    let middle = Point {
        x: found[0].rects[0].left + 1.0,
        y: (found[0].rects[0].bottom + found[0].rects[0].top) / 2.0,
    };
    assert_eq!(text.char_at(middle, 0.0), Some(7));

    let exact = FindOptions {
        match_case: true,
        ..FindOptions::default()
    };
    assert!(text.search("WORLD", exact).is_empty());
    assert!(text.search("", FindOptions::default()).is_empty());
}

#[test]
fn finds_web_addresses() {
    let document = open("weblinks.pdf");
    let links = document.page(0).unwrap().text().web_links();
    assert_eq!(links[0].url, "http://example.com?q=foo");
    assert!(links.iter().all(|link| !link.rects.is_empty()));
}

#[test]
fn walks_the_outline() {
    let items = open("bookmarks.pdf").outline();
    let titles: Vec<_> = items.iter().map(|i| (i.depth, i.title.as_str())).collect();
    assert_eq!(titles[0], (0, "A Good Beginning"));
    assert!(titles.iter().any(|(depth, _)| *depth == 1), "{titles:?}");
    assert!(
        items
            .iter()
            .any(|i| matches!(i.target, Some(Target::Page { .. }))),
        "{items:?}"
    );
}

#[test]
fn draws_a_page() {
    let document = open("hello_world.pdf");
    let page = document.page(0).unwrap();
    let options = RenderOptions::with_width(&page, 400);
    assert_eq!((options.width, options.height), (400, 400));
    let image = page.render(&options).unwrap();
    assert_eq!((image.width, image.height), (400, 400));
    assert_eq!(image.pixels.len(), 400 * 400 * 4);
    assert!(image.pixels.iter().skip(3).step_by(4).all(|a| *a == 255));
    let upright = drawn(&image, [255; 4]).expect("something is drawn");

    // What a search finds is where the pixels are.
    let text = page.text();
    let [left, top, right, bottom] = upright;
    for rect in text.rects(0, text.char_count()) {
        let a = page.to_image(
            &options,
            Point {
                x: rect.left,
                y: rect.top,
            },
        );
        let b = page.to_image(
            &options,
            Point {
                x: rect.right,
                y: rect.bottom,
            },
        );
        assert!(a.x >= left as f32 - 6.0 && b.x <= right as f32 + 6.0);
        assert!(a.y >= top as f32 - 6.0 && b.y <= bottom as f32 + 6.0);
        let back = page.to_page(&options, a);
        assert!((back.x - rect.left).abs() < 0.6 && (back.y - rect.top).abs() < 0.6);
    }

    // A quarter clockwise: the left edge becomes the top.
    let turned = page
        .render(&RenderOptions {
            rotation: Rotation::Quarter,
            ..options
        })
        .unwrap();
    let [t_left, t_top, t_right, t_bottom] = drawn(&turned, [255; 4]).unwrap();
    assert!(t_top.abs_diff(left) <= 2 && t_bottom.abs_diff(right) <= 2);
    assert!((399 - t_right).abs_diff(top) <= 2 && (399 - t_left).abs_diff(bottom) <= 2);
}

#[test]
fn colours_are_red_green_blue() {
    let document = open("hello_world.pdf");
    let page = document.page(0).unwrap();
    let image = page
        .render(&RenderOptions {
            background: [200, 100, 50],
            ..RenderOptions::new(100, 100)
        })
        .unwrap();
    assert_eq!(pixel(&image, 0, 0), [200, 100, 50, 255]);

    // Drawn the way PDFium's own programs do it, with blue first.
    use pdfium_rs::crates::{fxge, render};
    let mut bitmap = fxge::dib::DIBitmap::with_size(150, 90, fxge::dib::DibFormat::Bgrx).unwrap();
    bitmap.clear(0xffff_ffff);
    let bitmap = std::rc::Rc::new(std::cell::RefCell::new(bitmap));
    let flags = render::render_flags::ANNOT | render::render_flags::NO_NATIVETEXT;
    let options = render::PageRenderOptions::with_flags(flags);
    render::render_page_bitmap(page.inner(), &bitmap, 0, 0, 150, 90, 0, &options);
    let image = page.render(&RenderOptions::new(150, 90)).unwrap();
    let bitmap = bitmap.borrow();
    for y in 0..90 {
        for x in 0..150 {
            let [r, g, b, _] = pixel(&image, x, y);
            assert_eq!(bitmap.scanline(y as i32)[x * 4..x * 4 + 3], [b, g, r]);
        }
    }
}

#[test]
fn stops_and_refuses_impossible_sizes() {
    let document = open("hello_world.pdf");
    let page = document.page(0).unwrap();
    let cancelled = page.render(&RenderOptions {
        cancel: Some(&|| true),
        ..RenderOptions::new(100, 100)
    });
    assert_eq!(cancelled, None);
    assert_eq!(page.render(&RenderOptions::new(0, 100)), None);
    assert_eq!(page.render(&RenderOptions::new(u32::MAX, u32::MAX)), None);
}

#[test]
fn labels_and_links() {
    let document = open("page_labels.pdf");
    let labels: Vec<_> = (0..document.page_count())
        .map(|i| document.page_label(i))
        .collect();
    assert_eq!(labels[0].as_deref(), Some("i"), "{labels:?}");
    assert_eq!(document.page_label(document.page_count()), None);

    for name in ["bookmarks.pdf", "named_dests.pdf"] {
        let document = open(name);
        for i in 0..document.page_count() {
            // There are none; pages that are damaged are left out.
            assert!(document.page(i).is_none_or(|page| page.links().is_empty()));
        }
    }
}
