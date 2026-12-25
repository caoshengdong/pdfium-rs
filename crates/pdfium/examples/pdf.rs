// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Not a port.

//! Shows what is in a PDF file:
//!
//! ```text
//! cargo run --release -p pdfium-rs --example pdf -- info <file.pdf>
//! cargo run --release -p pdfium-rs --example pdf -- text <file.pdf> [page]
//! cargo run --release -p pdfium-rs --example pdf -- find <file.pdf> <text>
//! cargo run --release -p pdfium-rs --example pdf -- draw <file.pdf> <page> <width> <image.png>
//! ```
//!
//! Pages are counted from 1. The password of an encrypted file is taken from
//! the environment variable `PDF_PASSWORD`.

use std::error::Error;

use pdfium_rs::{Document, Image, RenderOptions, Target};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let password = std::env::var("PDF_PASSWORD").unwrap_or_default();
    let open = |file: &str| Document::open_with_password(file, &password);
    match args[..] {
        ["info", file] => info(&open(file)?),
        ["text", file] => {
            let document = open(file)?;
            for page in (0..document.page_count()).filter_map(|i| document.page(i)) {
                println!("{}", page.text().all());
            }
        }
        ["text", file, page] => {
            let page = open(file)?.page(index(page)?).ok_or("no such page")?;
            println!("{}", page.text().all());
        }
        ["find", file, text] => {
            let document = open(file)?;
            for i in 0..document.page_count() {
                let Some(page) = document.page(i) else {
                    continue;
                };
                for found in page.text().search(text, Default::default()) {
                    println!("page {}: {:?}", i + 1, found.rects);
                }
            }
        }
        ["draw", file, page, width, image] => {
            let page = open(file)?.page(index(page)?).ok_or("no such page")?;
            let options = RenderOptions::with_width(&page, width.parse()?);
            let drawn = page.render(&options).ok_or("could not be drawn")?;
            std::fs::write(image, png(&drawn))?;
        }
        _ => return Err("usage: info|text|find|draw <file.pdf> ...".into()),
    }
    Ok(())
}

fn index(page: &str) -> Result<usize, Box<dyn Error>> {
    Ok(page
        .parse::<usize>()?
        .checked_sub(1)
        .ok_or("pages start at 1")?)
}

fn info(document: &Document) {
    println!("title: {}", document.title());
    println!("author: {}", document.information("Author"));
    println!("pages: {}", document.page_count());
    if let Some((width, height)) = document.page_size(0) {
        println!("first page: {width} x {height} points");
    }
    for item in document.outline() {
        let target = match item.target {
            Some(Target::Page { index, .. }) => format!("page {}", index + 1),
            Some(Target::Uri(uri)) => uri,
            None => String::new(),
        };
        println!("{}{}  {target}", "  ".repeat(item.depth + 1), item.title);
    }
}

/// The image as a PNG file.
fn png(image: &Image) -> Vec<u8> {
    let mut rows = Vec::with_capacity((image.width * 4 + 1) * image.height);
    for row in image.pixels.chunks_exact(image.width * 4) {
        rows.push(0);
        rows.extend_from_slice(row);
    }
    let mut header = Vec::new();
    header.extend((image.width as u32).to_be_bytes());
    header.extend((image.height as u32).to_be_bytes());
    header.extend([8, 6, 0, 0, 0]);
    let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
    let data = miniz_oxide::deflate::compress_to_vec_zlib(&rows, 6);
    for (kind, data) in [(b"IHDR", header), (b"IDAT", data), (b"IEND", Vec::new())] {
        let start = file.len() + 4;
        file.extend((data.len() as u32).to_be_bytes());
        file.extend(kind);
        file.extend(data);
        let mut crc = !0u32;
        for byte in &file[start..] {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
            }
        }
        file.extend((!crc).to_be_bytes());
    }
    file
}
