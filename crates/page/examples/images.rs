// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Loads every image XObject of every PDF file of some directories.
//!
//! ```text
//! cargo run --release --offline -p pdfium-rs-page --example images -- [--seconds n] [--verbose] <dir>...
//! cargo run --release --offline -p pdfium-rs-page --example images -- --dump <file.pdf> [first object number]
//! ```
//!
//! An image is an object of the file that is a stream with the /Subtype
//! /Image. Each is loaded with its mask, with the resources of the first
//! page, and all its lines are decoded. It is loaded three times: as it is;
//! for a drawing a third of its size, which is how a JPEG image is decoded
//! smaller; and as for the soft mask of a DeviceCMYK group. Then it goes
//! through the cache of a page's images.
//!
//! The summary says how many images were loaded and how many were refused,
//! by the last filter and the family of the colour space, and why. With
//! `--verbose`, every image that is refused is printed. A file that panics
//! or takes longer than the time limit is reported; the exit status is then
//! 1.
//!
//! With `--dump`, the images of one file are printed as
//! `tests/data/ref/driver_images.cpp` prints them with PDFium, so that the
//! two can be compared.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use fpdf_page::colorspace::Family;
use fpdf_page::docpagedata::DocPageData;
use fpdf_page::image::Image;
use fpdf_page::pageimagecache::PageImageCache;
use fxcrt::Size;
use fxcrt::stream::FileAccessStream;
use fxge::dib::DIBBase;
use parser::decode::get_decoder_array;
use parser::{Dictionary, Document};

#[path = "../tests/common/mod.rs"]
mod common;

/// The greatest object number that is looked at.
const MAX_OBJ_NUM: u32 = 1_000_000;

/// Images whose lines take more than this are not decoded to the end.
const MAX_DECODED_SIZE: usize = 256 * 1024 * 1024;

struct File {
    doc: Rc<Document>,
    page_data: Rc<DocPageData>,
    /// Of the first page.
    resources: Option<Rc<Dictionary>>,
}

impl File {
    fn open(path: &Path) -> Option<File> {
        let file = FileAccessStream::create_from_filename(path).ok()?;
        let doc = Document::new(None, Some(DocPageData::new()));
        doc.load_doc(Rc::new(file), &"".into()).ok()?;
        let resources = if doc.get_page_count() > 0 {
            doc.get_page_dictionary(0)
                .and_then(|page| page.get_dict_for("Resources"))
        } else {
            None
        };
        Some(File {
            page_data: DocPageData::from_document(&doc)?,
            doc,
            resources,
        })
    }

    /// The images, from the object number `first` on.
    fn images(&self, first: u32) -> impl Iterator<Item = (u32, Rc<Image>)> {
        let last = self.doc.get_last_obj_num().min(MAX_OBJ_NUM);
        (first..=last).filter_map(|objnum| {
            let object = self.doc.get_or_parse_indirect_object(objnum)?;
            let dict = object.as_stream()?.get_dict();
            if dict.get_byte_string_for("Subtype") != "Image" {
                return None;
            }
            Some((objnum, self.page_data.get_image(objnum)?))
        })
    }
}

/// The three ways an image is loaded: the size it is drawn at, the colour
/// space of the group and whether it is for a soft mask.
fn variants(image: &Image) -> [(Size, Family, bool); 3] {
    let small = Size::new(image.get_pixel_width() / 3, image.get_pixel_height() / 3);
    [
        (Size::new(0, 0), Family::Unknown, false),
        (small, Family::Unknown, false),
        (Size::new(0, 0), Family::DeviceCMYK, true),
    ]
}

fn dump(path: &Path, first: u32) {
    let Some(file) = File::open(path) else {
        println!("not opened");
        return;
    };
    for (objnum, image) in file.images(first) {
        for (i, (size, family, load_mask)) in variants(&image).into_iter().enumerate() {
            let loaded =
                image.load_with_mask(None, file.resources.as_deref(), family, load_mask, size);
            println!("{objnum}.{i}{}", common::dump::image(&loaded));
        }
    }
}

/// The last filter and the colour space that the dictionary names.
fn kind_of(file: &File, dict: &Dictionary) -> (String, String) {
    let filter = match get_decoder_array(dict) {
        None => "invalid".to_string(),
        Some(filters) => match filters.last() {
            Some((filter, _)) => {
                let name = String::from_utf8_lossy(filter.as_bytes()).into_owned();
                if name.len() > 20 {
                    "other".to_string()
                } else {
                    name
                }
            }
            None => "none".to_string(),
        },
    };
    let color_space = if dict.get_boolean_for("ImageMask", false) {
        "image mask".to_string()
    } else {
        match dict.get_direct_object_for("ColorSpace") {
            None => "none".to_string(),
            Some(object) => file
                .page_data
                .get_color_space(Some(&object), file.resources.as_deref())
                .map_or("not loaded".to_string(), |cs| {
                    format!("{:?}", cs.get_family())
                }),
        }
    };
    (filter, color_space)
}

/// How many images of a kind were loaded, and why others were not.
#[derive(Default)]
struct Count {
    loaded: u64,
    with_mask: u64,
    refused: BTreeMap<String, u64>,
}

#[derive(Default)]
struct Stats {
    counts: BTreeMap<(String, String), Count>,
    lines: u64,
    reduced: u64,
    /// Images with a line that has not the length it should have.
    short_lines: u64,
    refusals: Vec<String>,
}

impl Stats {
    fn add(&mut self, other: Stats) {
        for (kind, count) in other.counts {
            let total = self.counts.entry(kind).or_default();
            total.loaded += count.loaded;
            total.with_mask += count.with_mask;
            for (reason, n) in count.refused {
                *total.refused.entry(reason).or_default() += n;
            }
        }
        self.lines += other.lines;
        self.reduced += other.reduced;
        self.short_lines += other.short_lines;
    }

    /// Decodes all lines, or the first of a very large image.
    fn decode(&mut self, dib: &dyn DIBBase) {
        let line_size = (dib.width() as usize * dib.bpp() as usize).div_ceil(8);
        let height = (MAX_DECODED_SIZE / line_size.max(1)).min(dib.height() as usize);
        let mut short = false;
        for line in 0..height {
            short |= dib.get_scanline(line as i32).len() < line_size;
        }
        self.lines += height as u64;
        self.short_lines += u64::from(short);
    }
}

fn process(path: &Path) -> Option<Stats> {
    let file = File::open(path)?;
    let resources = file.resources.as_deref();
    let mut stats = Stats::default();
    let cache = PageImageCache::new(&file.doc);
    for (objnum, image) in file.images(1) {
        let dict = image.get_dict();
        let kind = kind_of(&file, &dict);
        let mut full_width = 0;
        for (i, (size, family, load_mask)) in variants(&image).into_iter().enumerate() {
            let loaded = image.load_with_mask(None, resources, family, load_mask, size);
            if let Ok(loaded) = &loaded {
                stats.decode(&*loaded.bitmap);
                if let Some(mask) = &loaded.mask {
                    stats.decode(&**mask);
                }
                match i {
                    0 => full_width = loaded.bitmap.width(),
                    1 => stats.reduced += u64::from(loaded.bitmap.width() < full_width),
                    _ => {}
                }
            }
            if i > 0 {
                continue;
            }
            let count = stats.counts.entry(kind.clone()).or_default();
            match loaded {
                Ok(loaded) => {
                    count.loaded += 1;
                    count.with_mask += u64::from(loaded.mask.is_some());
                }
                Err(error) => {
                    *count.refused.entry(error.to_string()).or_default() += 1;
                    stats
                        .refusals
                        .push(format!("object {objnum}, {} {}: {error}", kind.0, kind.1));
                }
            }
        }
        for (size, family, load_mask) in variants(&image) {
            let _ = cache.get_cached_bitmap(&image, None, resources, family, load_mask, size);
        }
        cache.cache_optimization(32 * 1024 * 1024);
    }
    Some(stats)
}

enum Run {
    Done(Option<Stats>, Duration),
    Panicked,
    TimedOut,
}

fn run_with_limit(path: PathBuf, limit: Duration) -> Run {
    let (sender, receiver) = mpsc::channel();
    let start = Instant::now();
    let handle = std::thread::Builder::new()
        .name("corpus-file".into())
        .stack_size(8 * 1024 * 1024)
        .spawn(move || {
            let stats = process(&path);
            let _ = sender.send(stats);
        });
    let Ok(handle) = handle else {
        return Run::Panicked;
    };
    match receiver.recv_timeout(limit) {
        Ok(stats) => {
            let _ = handle.join();
            Run::Done(stats, start.elapsed())
        }
        Err(mpsc::RecvTimeoutError::Timeout) => Run::TimedOut,
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            let _ = handle.join();
            Run::Panicked
        }
    }
}

/// Runs the files, several at a time, and calls `done` with each.
fn run_all(files: &[PathBuf], limit: Duration, mut done: impl FnMut(&Path, Run)) {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let (sender, receiver) = mpsc::channel();
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            let sender = sender.clone();
            let next = &next;
            scope.spawn(move || {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(path) = files.get(i) else {
                        return;
                    };
                    if sender
                        .send((i, run_with_limit(path.clone(), limit)))
                        .is_err()
                    {
                        return;
                    }
                }
            });
        }
        drop(sender);
        for (i, run) in receiver {
            done(&files[i], run);
        }
    });
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1).peekable();
    if args.next_if_eq("--dump").is_some() {
        let Some(path) = args.next() else {
            eprintln!("usage: images --dump <file.pdf> [first object number]");
            return ExitCode::from(2);
        };
        let first = args.next().and_then(|arg| arg.parse().ok()).unwrap_or(1);
        dump(Path::new(&path), first);
        return ExitCode::SUCCESS;
    }

    let mut verbose = false;
    let mut limit = Duration::from_secs(20);
    let mut files = Vec::new();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--verbose" => verbose = true,
            "--seconds" => {
                let seconds = args.next().and_then(|arg| arg.parse().ok());
                limit = Duration::from_secs(seconds.unwrap_or(20));
            }
            dir => match std::fs::read_dir(dir) {
                Ok(entries) => files.extend(
                    entries
                        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                        .filter(|path| path.is_file()),
                ),
                Err(error) => {
                    eprintln!("cannot read {dir}: {error}");
                    return ExitCode::from(2);
                }
            },
        }
    }
    if files.is_empty() {
        eprintln!("usage: images [--seconds n] [--verbose] <dir>...");
        return ExitCode::from(2);
    }
    files.sort();

    let mut total = Stats::default();
    let (mut opened, mut not_opened, mut panicked, mut timed_out) = (0, 0, 0, 0);
    let mut slowest = (Duration::ZERO, String::new());
    run_all(&files, limit, |path, run| {
        let name = path.display();
        match run {
            Run::Done(stats, elapsed) => {
                if elapsed > slowest.0 {
                    slowest = (elapsed, name.to_string());
                }
                match stats {
                    Some(stats) => {
                        opened += 1;
                        if verbose {
                            for refusal in &stats.refusals {
                                println!("{name}: {refusal}");
                            }
                        }
                        total.add(stats);
                    }
                    None => not_opened += 1,
                }
            }
            Run::Panicked => {
                println!("{name}: PANIC");
                panicked += 1;
            }
            Run::TimedOut => {
                println!("{name}: TIMEOUT after {} s", limit.as_secs());
                timed_out += 1;
            }
        }
    });

    println!(
        "{} files: {opened} opened, {not_opened} not opened, {panicked} panicked, {timed_out} timed out",
        files.len()
    );
    println!(
        "{:<16} {:<12} {:>7} {:>9} {:>8}",
        "filter", "color space", "loaded", "with mask", "refused"
    );
    let (mut loaded, mut with_mask, mut refused) = (0, 0, 0);
    let mut reasons: BTreeMap<&str, u64> = BTreeMap::new();
    for ((filter, color_space), count) in &total.counts {
        let n: u64 = count.refused.values().sum();
        let why: Vec<String> = count
            .refused
            .iter()
            .map(|(reason, n)| format!("{reason} ({n})"))
            .collect();
        println!(
            "{filter:<16} {color_space:<12} {:>7} {:>9} {n:>8}  {}",
            count.loaded,
            count.with_mask,
            why.join(", ")
        );
        loaded += count.loaded;
        with_mask += count.with_mask;
        refused += n;
        for (reason, n) in &count.refused {
            *reasons.entry(reason).or_default() += n;
        }
    }
    println!(
        "{:<16} {:<12} {loaded:>7} {with_mask:>9} {refused:>8}",
        "all", ""
    );
    for (reason, n) in reasons {
        println!("refused: {reason}: {n}");
    }
    println!(
        "lines decoded: {}; images decoded smaller: {}; bitmaps with a line that is too short: {}",
        total.lines, total.reduced, total.short_lines
    );
    println!(
        "slowest file: {} ({:.2} s)",
        slowest.1,
        slowest.0.as_secs_f64()
    );

    if panicked == 0 && timed_out == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
