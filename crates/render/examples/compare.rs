// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Renders pages and compares them with what PDFium made of them:
//!
//! ```text
//! compare <file.pdf or folder> <folder of the renders of PDFium> [options]
//!   --only <text>   only the files that have this in their name
//!   --out <folder>  write a PNG for each page that differs: the port,
//!                   PDFium, and where they differ, side by side
//!   --all           print the pages that are identical too
//!   --threads <n>   4 if not given
//!   --flags <hex>   more flags of `FPDF_RenderPageBitmap`
//!   --rotate <n>    quarters clockwise
//!   --forced        with the colours blue, green, red and pink for paths
//!                   filled, paths stroked, text filled and text stroked
//! ```
//!
//! A render of PDFium is `<file name>.<page>.plain.bgra`, or `.annot.bgra`
//! with annotations: a line `width height`, then BGRx. It was drawn on white
//! with `FPDF_RenderPageBitmap` so that the page fills it.
//!
//! The last lines count the pages that are identical, that differ by no more
//! than 2 of 255, and the others; the order is by how much differs.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use fpdf_render::{
    ColorScheme, DocRenderData, PageRenderOptions, RenderProgress, render_flags, render_page_bitmap,
};
use fxcrt::ByteString;
use fxcrt::stream::FileAccessStream;
use fxge::FontMgr;
use fxge::dib::{DIBitmap, DibFormat};
use page::docpagedata::DocPageData;
use page::page::Page;
use parser::Document;

/// Longer than this for a page and the port is said to hang.
const LIMIT: Duration = Duration::from_secs(50);

struct Options {
    renders: PathBuf,
    out: Option<PathBuf>,
    all: bool,
    flags: u32,
    rotate: i32,
    color_scheme: Option<ColorScheme>,
}

struct Reference {
    name: String,
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

struct Outcome {
    name: String,
    /// The number of pixels that differ and the largest difference, or what
    /// went wrong.
    result: Result<(usize, u8), String>,
    pixels: usize,
}

fn read_reference(renders: &Path, name: &str) -> Option<Reference> {
    let data = std::fs::read(renders.join(format!("{name}.bgra"))).ok()?;
    let end = data.iter().position(|b| *b == b'\n')?;
    let line = std::str::from_utf8(&data[..end]).ok()?;
    let (width, height) = line.split_once(' ')?;
    let (width, height) = (width.parse().ok()?, height.parse().ok()?);
    let pixels = data[end + 1..].to_vec();
    (pixels.len() == width * height * 4).then(|| Reference {
        name: name.to_string(),
        width,
        height,
        pixels,
    })
}

/// The pages of a file that PDFium has rendered.
fn references(file: &Path, options: &Options) -> Vec<(i32, bool, Reference)> {
    let file_name = file.file_name().unwrap_or_default().to_string_lossy();
    let mut found = Vec::new();
    // A page PDFium could not load has no render, so a gap is not the end.
    let mut missing = 0;
    for page in 0.. {
        let before = found.len();
        for kind in ["plain", "annot"] {
            let name = format!("{file_name}.{page}.{kind}");
            if let Some(reference) = read_reference(&options.renders, &name) {
                found.push((page, kind == "annot", reference));
            }
        }
        missing = if found.len() == before {
            missing + 1
        } else {
            0
        };
        if missing > 100 {
            break;
        }
    }
    found
}

fn compare(
    page: &Page,
    annot: bool,
    reference: &Reference,
    options: &Options,
) -> Result<(usize, u8), String> {
    let (width, height) = (reference.width, reference.height);
    let mut bitmap =
        DIBitmap::with_size(width as i32, height as i32, DibFormat::Bgrx).ok_or("no bitmap")?;
    bitmap.clear(0xffff_ffff);
    let bitmap = Rc::new(RefCell::new(bitmap));
    let mut flags = render_flags::NO_NATIVETEXT | options.flags;
    if annot {
        flags |= render_flags::ANNOT;
    }
    let start = Instant::now();
    let cancel = || start.elapsed() > LIMIT;
    let render_options = PageRenderOptions {
        flags,
        cancel: Some(&cancel),
        color_scheme: options.color_scheme,
    };
    let (w, h) = (width as i32, height as i32);
    match render_page_bitmap(page, &bitmap, 0, 0, w, h, options.rotate, &render_options) {
        RenderProgress::Done => {}
        RenderProgress::Stopped if start.elapsed() > LIMIT => return Err("HANGS".into()),
        progress => println!("{} {progress:?}", reference.name),
    }

    let bitmap = bitmap.borrow();
    let ours: Vec<u8> = (0..h)
        .flat_map(|y| &bitmap.scanline(y)[..width * 4])
        .copied()
        .collect();
    let mut count = 0;
    let mut largest = 0;
    for (a, b) in ours
        .as_chunks::<4>()
        .0
        .iter()
        .zip(reference.pixels.as_chunks::<4>().0)
    {
        let difference = (0..3).map(|i| a[i].abs_diff(b[i])).max().unwrap_or(0);
        count += usize::from(difference != 0);
        largest = largest.max(difference);
    }
    if count != 0
        && let Some(out) = &options.out
    {
        write_png(
            &out.join(format!("{}.png", reference.name)),
            &ours,
            reference,
        );
    }
    Ok((count, largest))
}

fn compare_file(file: &Path, options: &Options) -> Vec<Outcome> {
    let references = references(file, options);
    let fail = |message: &str| {
        references
            .iter()
            .map(|(_, _, reference)| Outcome {
                name: reference.name.clone(),
                result: Err(message.to_string()),
                pixels: 0,
            })
            .collect()
    };
    if references.is_empty() {
        return Vec::new();
    }
    let Ok(stream) = FileAccessStream::create_from_filename(file) else {
        return fail("cannot be opened");
    };
    let page_data = DocPageData::with_font_mgr(Rc::new(FontMgr::with_system_fonts(None)));
    let doc = Document::new(Some(DocRenderData::new()), Some(page_data));
    if let Err(error) = doc.load_doc(Rc::new(stream), &ByteString::new()) {
        return fail(&format!("does not load: {error:?}"));
    }
    let mut outcomes = Vec::new();
    let mut page: Option<(i32, Option<Page>)> = None;
    for (index, annot, reference) in &references {
        if page.as_ref().is_none_or(|(i, _)| i != index) {
            let mut new_page = Page::load(&doc, *index);
            if let Some(page) = &mut new_page {
                page.parse_content();
            }
            page = Some((*index, new_page));
        }
        let result = match &page {
            Some((_, Some(page))) => compare(page, *annot, reference, options),
            _ => Err("no page".into()),
        };
        outcomes.push(Outcome {
            name: reference.name.clone(),
            result,
            pixels: reference.width * reference.height,
        });
    }
    outcomes
}

/// The three pictures side by side as a PNG without compression.
fn write_png(path: &Path, ours: &[u8], reference: &Reference) {
    let (width, height) = (reference.width, reference.height);
    let mut raw = Vec::with_capacity((width * 9 + 1) * height);
    for y in 0..height {
        let row = y * width * 4..(y + 1) * width * 4;
        let (a, b) = (&ours[row.clone()], &reference.pixels[row]);
        raw.push(0);
        for line in [a, b] {
            raw.extend(
                line.as_chunks::<4>()
                    .0
                    .iter()
                    .flat_map(|p| [p[2], p[1], p[0]]),
            );
        }
        for (a, b) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0) {
            let difference = (0..3).map(|i| a[i].abs_diff(b[i])).max().unwrap_or(0);
            // Small differences are to be seen too.
            let v = if difference == 0 {
                0
            } else {
                difference.saturating_mul(2).max(60)
            };
            raw.extend([v, v, v]);
        }
    }

    let mut data = vec![0x78, 0x01];
    let mut chunks = raw.chunks(0xffff).peekable();
    while let Some(chunk) = chunks.next() {
        data.push(u8::from(chunks.peek().is_none()));
        data.extend((chunk.len() as u16).to_le_bytes());
        data.extend((!(chunk.len() as u16)).to_le_bytes());
        data.extend(chunk);
    }
    let (mut s1, mut s2) = (1_u32, 0_u32);
    for byte in &raw {
        s1 = (s1 + u32::from(*byte)) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    data.extend(((s2 << 16) | s1).to_be_bytes());

    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |name: &[u8], data: &[u8]| {
        png.extend((data.len() as u32).to_be_bytes());
        let start = png.len();
        png.extend(name);
        png.extend(data);
        let mut crc = !0_u32;
        for byte in &png[start..] {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
            }
        }
        png.extend((!crc).to_be_bytes());
    };
    let mut header = Vec::new();
    header.extend((width as u32 * 3).to_be_bytes());
    header.extend((height as u32).to_be_bytes());
    header.extend([8, 2, 0, 0, 0]);
    chunk(b"IHDR", &header);
    chunk(b"IDAT", &data);
    chunk(b"IEND", &[]);
    if let Err(error) = std::fs::write(path, png) {
        println!("{}: {error}", path.display());
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut paths = Vec::new();
    let mut options = Options {
        renders: PathBuf::new(),
        out: None,
        all: false,
        flags: 0,
        rotate: 0,
        color_scheme: None,
    };
    let mut only = String::new();
    let mut threads = 4;
    while let Some(arg) = args.next() {
        let mut value = || args.next().expect("a value after the option");
        match arg.as_str() {
            "--only" => only = value(),
            "--out" => options.out = Some(value().into()),
            "--all" => options.all = true,
            "--flags" => {
                options.flags = u32::from_str_radix(&value(), 16).expect("flags");
            }
            "--rotate" => options.rotate = value().parse().expect("a number of quarters"),
            "--forced" => {
                options.color_scheme = Some(ColorScheme {
                    path_fill_color: 0xff00_00ff,
                    path_stroke_color: 0xff00_ff00,
                    text_fill_color: 0xffff_0000,
                    text_stroke_color: 0xffff_00ff,
                });
            }
            "--threads" => threads = value().parse().expect("a number of threads"),
            _ => paths.push(PathBuf::from(arg)),
        }
    }
    let [input, renders] = &paths[..] else {
        eprintln!("compare <file.pdf or folder> <renders> [--only text] [--out folder] [--all]");
        return;
    };
    options.renders = renders.clone();
    if let Some(out) = &options.out {
        std::fs::create_dir_all(out).expect("the output folder");
    }

    let mut files = if input.is_dir() {
        std::fs::read_dir(input)
            .expect("a folder")
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|file| file.extension().is_some_and(|extension| extension == "pdf"))
            .filter(|file| file.to_string_lossy().contains(&only))
            .collect()
    } else {
        vec![input.clone()]
    };
    files.sort();

    let next = AtomicUsize::new(0);
    let outcomes = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            // The size of the main thread's stack.
            let builder = std::thread::Builder::new().stack_size(8 << 20);
            let run = || {
                while let Some(file) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let start = Instant::now();
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        compare_file(file, &options)
                    }));
                    if start.elapsed() > Duration::from_secs(5) {
                        println!("{} took {:?}", file.display(), start.elapsed());
                    }
                    match result {
                        Ok(result) => outcomes.lock().unwrap().extend(result),
                        Err(_) => outcomes.lock().unwrap().push(Outcome {
                            name: file.display().to_string(),
                            result: Err("PANIC".into()),
                            pixels: 0,
                        }),
                    }
                }
            };
            builder.spawn_scoped(scope, run).expect("a thread");
        }
    });

    let mut outcomes = outcomes.into_inner().unwrap();
    outcomes.sort_by(|a, b| {
        let weight = |outcome: &Outcome| match outcome.result {
            Ok((count, largest)) => count as u64 * u64::from(largest),
            Err(_) => u64::MAX,
        };
        weight(b).cmp(&weight(a)).then_with(|| a.name.cmp(&b.name))
    });
    let (mut same, mut close, mut other, mut failed) = (0, 0, 0, 0);
    for outcome in &outcomes {
        match &outcome.result {
            Ok((0, _)) => {
                same += 1;
                if options.all {
                    println!("{:<70} identical", outcome.name);
                }
            }
            Ok((count, largest)) => {
                if *largest <= 2 {
                    close += 1;
                } else {
                    other += 1;
                }
                let percent = *count as f64 * 100.0 / outcome.pixels as f64;
                println!(
                    "{:<70} {count:>8} px {percent:>6.2}% max {largest}",
                    outcome.name
                );
            }
            Err(message) => {
                failed += 1;
                println!("{:<70} {message}", outcome.name);
            }
        }
    }
    println!(
        "{} pages: {same} identical, {close} within 2, {other} others, {failed} failed",
        outcomes.len()
    );
}
