// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Renders damaged copies of files, which are made in memory, to see that
//! nothing panics or takes for ever:
//!
//! ```text
//! damage <folder> <copies of each file> [seed] [threads]
//! ```
//!
//! Prints the copies that panic and those that take longer than two seconds
//! for a page. The same seed makes the same copies; with a number of copies
//! of 0 the files are rendered as they are.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use fpdf_render::{
    DocRenderData, PageRenderOptions, RenderProgress, render_flags, render_page_bitmap,
};
use fxcrt::ByteString;
use fxcrt::stream::ReadOnlySpanStream;
use fxge::dib::{DIBitmap, DibFormat};
use page::docpagedata::DocPageData;
use page::page::Page;
use parser::Document;

/// xorshift64*
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, limit: usize) -> usize {
        (self.next() >> 16) as usize % limit.max(1)
    }
}

fn damage(data: &mut Vec<u8>, random: &mut Random) {
    if data.is_empty() {
        return;
    }
    for _ in 0..1 + random.below(12) {
        let at = random.below(data.len());
        match random.below(8) {
            0 => data[at] = random.next() as u8,
            1 => data[at] ^= 1 << random.below(8),
            // Numbers are what matters most: change a digit, make one longer.
            2..=4 => {
                if let Some(digit) = data[at..].iter().position(u8::is_ascii_digit) {
                    data[at + digit] = b"0123456789-."[random.below(12)];
                }
            }
            5 => {
                if let Some(digit) = data[at..].iter().position(u8::is_ascii_digit) {
                    let more = [&b"99999"[..], b"-", b"00000000", b".", b"1e9"][random.below(5)];
                    data.splice(at + digit..at + digit, more.iter().copied());
                }
            }
            6 => {
                let end = (at + 1 + random.below(40)).min(data.len());
                data.drain(at..end);
            }
            _ => {
                let end = (at + 1 + random.below(200)).min(data.len());
                let piece = data[at..end].to_vec();
                let to = random.below(data.len());
                data.splice(to..to, piece);
            }
        }
        if data.is_empty() {
            return;
        }
    }
    if random.below(20) == 0 {
        data.truncate(random.below(data.len()));
    }
}

/// Renders the first pages; the longest time that one took.
fn render(data: Vec<u8>) -> (Duration, bool) {
    let doc = Document::new(Some(DocRenderData::new()), Some(DocPageData::new()));
    let mut longest = Duration::ZERO;
    let mut stopped = false;
    if doc
        .load_doc(Rc::new(ReadOnlySpanStream::new(data)), &ByteString::new())
        .is_err()
    {
        return (longest, stopped);
    }
    for index in 0..doc.get_page_count().min(2) {
        let start = Instant::now();
        let Some(mut page) = Page::load(&doc, index) else {
            continue;
        };
        page.parse_content();
        let (w, h) = (page.get_page_width(), page.get_page_height());
        let scale = (1500.0 / w.max(h)).min(1.0);
        let (w, h) = ((w * scale).ceil() as i32, (h * scale).ceil() as i32);
        if let Some(mut bitmap) = DIBitmap::with_size(w, h, DibFormat::Bgrx) {
            bitmap.clear(0xffff_ffff);
            let bitmap = Rc::new(RefCell::new(bitmap));
            let options = PageRenderOptions::with_flags(render_flags::ANNOT);
            stopped |= render_page_bitmap(&page, &bitmap, 0, 0, w, h, 0, &options)
                == RenderProgress::Stopped;
        }
        longest = longest.max(start.elapsed());
    }
    (longest, stopped)
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let number = |i: usize, default| args.get(i).map_or(default, |arg| arg.parse().unwrap());
    let Some(folder) = args.first() else {
        eprintln!(
            "damage <folder> <copies of each file> [seed] [threads] [folder for the slow ones]"
        );
        return;
    };
    let copies = number(1, 1);
    let seed = number(2, 1) as u64;
    let threads = number(3, 4);
    let save = args.get(4).map(PathBuf::from);
    let mut files: Vec<_> = std::fs::read_dir(Path::new(folder))
        .expect("a folder")
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|file| file.extension().is_some_and(|extension| extension == "pdf"))
        .collect();
    files.sort();

    let next = AtomicUsize::new(0);
    let panics = AtomicUsize::new(0);
    let rendered = AtomicUsize::new(0);
    let slowest = Mutex::new((Duration::ZERO, String::new()));
    let jobs = files.len() * copies.max(1);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            // What std gives to threads.
            let builder = std::thread::Builder::new().stack_size(2 << 20);
            let run = || {
                loop {
                    let job = next.fetch_add(1, Ordering::Relaxed);
                    if job >= jobs {
                        break;
                    }
                    let file = &files[job % files.len()];
                    let copy = job / files.len();
                    let Ok(mut data) = std::fs::read(file) else {
                        continue;
                    };
                    if copies > 0 {
                        let mut random = Random(
                            (seed << 40) ^ (job as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15),
                        );
                        damage(&mut data, &mut random);
                    }
                    let name = format!("{} copy {copy}", file.display());
                    match std::panic::catch_unwind(|| render(data.clone())) {
                        Ok((time, stopped)) => {
                            rendered.fetch_add(1, Ordering::Relaxed);
                            if stopped || time > Duration::from_secs(2) {
                                if let Some(save) = &save {
                                    let _ =
                                        std::fs::write(save.join(format!("slow{job}.pdf")), &data);
                                }
                                println!(
                                    "{name}: {time:?} {}",
                                    if stopped { "stopped" } else { "" }
                                );
                            }
                            let mut slowest = slowest.lock().unwrap();
                            if time > slowest.0 {
                                *slowest = (time, name);
                            }
                        }
                        Err(_) => {
                            println!("{name}: PANIC");
                            panics.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
            };
            builder.spawn_scoped(scope, run).expect("a thread");
        }
    });
    let slowest = slowest.into_inner().unwrap();
    println!(
        "{} copies done, {} panics, slowest page {:?}: {}",
        rendered.into_inner(),
        panics.into_inner(),
        slowest.0,
        slowest.1
    );
}
