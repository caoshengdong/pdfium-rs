// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Compares the text of PDF files with what the real PDFium finds there.
//!
//! ```text
//! corpus <reftext> <max pages> <PDF file or folder>...
//! corpus damage <rounds> <PDF file or folder>...
//! ```
//!
//! `reftext` is the program of `tools/reftext.cpp`. It is started for each
//! file and prints all characters with their attributes, and what it finds
//! for a number of ranges, points, rectangles and words, which are then asked
//! for here. `damage` changes random bytes of the files in memory and only
//! looks at whether something panics or takes long.
//!
//! PDFium takes fonts that are not in the file from the computer. This crate
//! does not depend on the one with the font manager, so the fonts that are
//! built in are used here, and `NOFONTS` must be in the environment for PDFium
//! to do the same. A program that includes this file as a module and calls
//! [`run`] can hand over others.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use fpdftext::{FindOptions, TextPage};
use fxcrt::stream::ReadOnlySpanStream;
use fxcrt::{FloatRect, PointF, SizeF};
use page::docpagedata::DocPageData;
use page::page::Page;
use parser::Document;

const THREADS: usize = 4;
/// When a file is said to hang.
const TIMEOUT: Duration = Duration::from_secs(50);
/// How many differences are printed for each kind of them and file.
const SHOWN: usize = 2;
/// Coordinates that differ by less are only not the same bits.
const NEAR: f32 = 0.005;

/// What is counted: how many were compared and how many are the same.
const KINDS: [&str; 20] = [
    "files",
    "pages",
    "pages: count of chars",
    "pages: text",
    "chars",
    "chars: unicode",
    "chars: type",
    "chars: box, exact",
    "chars: box, near",
    "chars: loose box, exact",
    "chars: loose box, near",
    "chars: origin, near",
    "chars: matrix, near",
    "chars: size, angle, weight, color",
    "rectangles of ranges",
    "texts of ranges",
    "indices at positions",
    "texts in rectangles",
    "searches",
    "pages: web links",
];

#[derive(Default)]
struct Counts {
    compared: [usize; KINDS.len()],
    same: [usize; KINDS.len()],
    links: usize,
    matches: usize,
}

struct Report {
    counts: Counts,
    shown: [usize; KINDS.len()],
    lines: Vec<String>,
}

impl Report {
    fn check(&mut self, kind: &str, same: bool, what: impl FnOnce() -> String) -> bool {
        let kind = KINDS.iter().position(|name| *name == kind).expect("a kind");
        self.counts.compared[kind] += 1;
        self.counts.same[kind] += usize::from(same);
        if !same {
            self.shown[kind] += 1;
            if self.shown[kind] <= SHOWN {
                self.lines.push(format!("  {}: {}", KINDS[kind], what()));
            }
        }
        same
    }
}

/// The output of `reftext`.
struct Words<'a>(std::slice::Iter<'a, [u8; 4]>);

impl Words<'_> {
    fn next(&mut self) -> Option<u32> {
        self.0.next().map(|word| u32::from_le_bytes(*word))
    }

    fn u(&mut self) -> u32 {
        self.next().expect("the reference program has ended early")
    }

    fn index(&mut self) -> usize {
        self.u() as usize
    }

    fn f<const N: usize>(&mut self) -> [f32; N] {
        [(); N].map(|()| f32::from_bits(self.u()))
    }

    fn list(&mut self) -> Vec<u32> {
        let count = self.u();
        (0..count).map(|_| self.u()).collect()
    }

    fn str(&mut self) -> Vec<u16> {
        self.list().into_iter().map(|c| c as u16).collect()
    }

    fn rects(&mut self) -> Vec<[f32; 4]> {
        let count = self.u() as i32;
        (0..count).map(|_| self.f()).collect()
    }
}

fn near(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a == b || (a - b).abs() < NEAR.max(a.abs() * 1e-5) || (a.is_nan() && b.is_nan())
        })
}

fn exact(a: &[f32], b: &[f32]) -> bool {
    a.iter()
        .map(|v| v.to_bits())
        .eq(b.iter().map(|v| v.to_bits()))
}

fn rect(rect: &FloatRect) -> [f32; 4] {
    [rect.left, rect.bottom, rect.right, rect.top]
}

fn rects_near(ours: &[FloatRect], theirs: &[[f32; 4]]) -> bool {
    ours.len() == theirs.len() && ours.iter().zip(theirs).all(|(a, b)| near(&rect(a), b))
}

fn lossy(str: &[u16]) -> String {
    String::from_utf16_lossy(str)
}

fn load(data: Vec<u8>, page_data: Rc<DocPageData>) -> Option<Rc<Document>> {
    let doc = Document::new(None, Some(page_data));
    let stream = Rc::new(ReadOnlySpanStream::new(data));
    doc.load_doc(stream, &"".into()).ok()?;
    Some(doc)
}

fn load_page(doc: &Rc<Document>, index: i32) -> Option<TextPage> {
    let mut page = Page::load(doc, index)?;
    page.parse_content();
    Some(TextPage::load(&page))
}

/// Compares the characters of a page. False if there are not as many, or not
/// the same.
fn compare_chars(report: &mut Report, words: &mut Words<'_>, text: &TextPage, at: &str) -> bool {
    let count = words.index();
    let all = words.str();
    let same_count = report.check("pages: count of chars", count == text.count_chars(), || {
        format!("{at}: {} and in PDFium {count}", text.count_chars())
    });
    let ours = text.get_text(0, usize::MAX);
    let same_text = report.check("pages: text", ours == all, || {
        let same = ours.iter().zip(&all).take_while(|(a, b)| a == b).count();
        let part = |text: &[u16]| lossy(&text[same.saturating_sub(15)..text.len().min(same + 25)]);
        format!("{at}: {:?} and in PDFium {:?}", part(&ours), part(&all))
    });
    for i in 0..count {
        let unicode = words.u();
        let flags = words.u();
        let char_box = words.f::<4>();
        let loose = words.f::<4>();
        let origin = words.f::<2>();
        let matrix = words.f::<6>();
        let [size, angle] = words.f();
        let weight = words.u();
        let color = words.u();
        if !same_count {
            continue;
        }
        let info = text.get_char_info(i).expect("a character");
        let at = format!("{at}, char {i} {:?}", char::from_u32(unicode));
        report.check("chars", true, String::new);
        report.check("chars: unicode", info.unicode() == unicode, || {
            format!("{at}: {:x} and in PDFium {unicode:x}", info.unicode())
        });
        let our_flags = [
            text.is_generated(i),
            text.is_hyphen(i),
            text.has_unicode_map_error(i),
            Some(text.get_text_object(i).is_some()),
        ];
        let our_flags = our_flags
            .iter()
            .rev()
            .fold(0, |flags, flag| flags << 1 | u32::from(*flag == Some(true)));
        report.check("chars: type", our_flags == flags, || {
            format!("{at}: {our_flags:x} and in PDFium {flags:x}")
        });
        let mut floats = |kind: &str, ours: &[f32], theirs: &[f32], exact_kind: Option<&str>| {
            if let Some(kind) = exact_kind {
                report.check(kind, exact(ours, theirs), || {
                    format!("{at}: {ours:?} and in PDFium {theirs:?}")
                });
            }
            report.check(kind, near(ours, theirs), || {
                format!("{at}: {ours:?} and in PDFium {theirs:?}")
            });
        };
        let our_box = rect(info.char_box());
        floats(
            "chars: box, near",
            &our_box,
            &char_box,
            Some("chars: box, exact"),
        );
        let our_loose = rect(info.loose_char_box());
        let exact_kind = Some("chars: loose box, exact");
        floats("chars: loose box, near", &our_loose, &loose, exact_kind);
        let our_origin = [info.origin().x, info.origin().y];
        floats("chars: origin, near", &our_origin, &origin, None);
        let m = info.matrix();
        let our_matrix = [m.a, m.b, m.c, m.d, m.e, m.f];
        floats("chars: matrix, near", &our_matrix, &matrix, None);
        let ours = [text.get_font_size(i), text.get_char_angle(i)].map(|v| v.unwrap_or(-1.0));
        let our_weight = text.get_font_weight(i).unwrap_or(-1) as u32;
        let our_color = text.get_fill_color(i).map_or(0, u32::from_le_bytes);
        let same = near(&ours, &[size, angle]) && our_weight == weight && our_color == color;
        report.check("chars: size, angle, weight, color", same, || {
            format!(
                "{at}: {ours:?} {our_weight} {our_color:x} and in PDFium \
                 {size} {angle} {weight} {color:x}"
            )
        });
    }
    same_count && same_text
}

/// Compares what PDFium was asked about a page.
fn compare_answers(
    report: &mut Report,
    words: &mut Words<'_>,
    tag: [u8; 4],
    text: &TextPage,
    same_chars: bool,
    at: &str,
) {
    // Where the characters differ, the rest does. It is only read.
    let mut check = |kind: &str, same: bool, what: &dyn Fn() -> String| {
        if same_chars {
            report.check(kind, same, || format!("{at}: {}", what()));
        }
    };
    match &tag {
        b"rect" => {
            let (start, count) = (words.index(), words.index());
            let theirs = words.rects();
            let ours = text.get_rect_array(start, count);
            check("rectangles of ranges", rects_near(&ours, &theirs), &|| {
                format!("{start}, {count}: {ours:?} and in PDFium {theirs:?}")
            });
        }
        b"text" => {
            let (start, count) = (words.index(), words.index());
            let theirs = words.str();
            let ours = text.get_text(start, count);
            check("texts of ranges", ours == theirs, &|| {
                let (ours, theirs) = (lossy(&ours), lossy(&theirs));
                format!("{start}, {count}: {ours:?} and in PDFium {theirs:?}")
            });
        }
        b"spot" => {
            let [x, y, tolerance] = words.f();
            let theirs = words.u() as i32;
            let ours = text
                .get_index_at_pos(PointF::new(x, y), SizeF::new(tolerance, tolerance))
                .map_or(-1, |index| index as i32);
            check("indices at positions", ours == theirs, &|| {
                format!("{x} {y} within {tolerance}: {ours} and in PDFium {theirs}")
            });
        }
        b"area" => {
            let [left, top, right, bottom] = words.f().map(|v: f32| f64::from(v));
            let theirs = lossy(&words.str());
            let ours = text.get_bounded_text(left, top, right, bottom);
            check("texts in rectangles", ours == theirs, &|| {
                format!("{left} {top} {right} {bottom}: {ours:?} and in PDFium {theirs:?}")
            });
        }
        b"find" => {
            // PDFium makes one character of a surrogate pair.
            let what: Vec<u32> = char::decode_utf16(words.str())
                .map(|c| c.map_or_else(|half| half.unpaired_surrogate().into(), u32::from))
                .collect();
            let (flags, start) = (words.u(), words.u());
            let theirs = [words.list(), words.list()];
            let options = FindOptions {
                match_case: flags & 1 != 0,
                match_whole_word: flags & 2 != 0,
                consecutive: flags & 4 != 0,
            };
            let start_index = (start != u32::MAX).then_some(start as usize);
            let mut find = fpdftext::TextPageFind::create_wide(text, &what, options, start_index);
            let mut ours = [Vec::new(), Vec::new()];
            while ours[0].len() < 80 && find.find_next() {
                ours[0].extend([find.get_cur_order() as u32, find.get_matched_count() as u32]);
            }
            while ours[1].len() < 12 && find.find_prev() {
                ours[1].extend([find.get_cur_order() as u32, find.get_matched_count() as u32]);
            }
            check("searches", ours == theirs, &|| {
                let what: String = what.iter().filter_map(|&c| char::from_u32(c)).collect();
                format!("{what:?} {flags} from {start}: {ours:?} and in PDFium {theirs:?}")
            });
            if same_chars {
                report.counts.matches += (theirs[0].len() + theirs[1].len()) / 2;
            }
        }
        b"webs" => {
            let links = text.load_web_links();
            let count = words.index();
            let mut same = links.count_links() == count;
            let mut both = Vec::new();
            for i in 0..count {
                let url = lossy(&words.str());
                let (start, length) = (words.index(), words.index());
                let theirs = words.rects();
                let range = links.get_text_range(i);
                same &= links.get_url(i) == Some(url.as_str())
                    && range.is_some_and(|range| range.start == start && range.count == length)
                    && rects_near(links.get_rects(i), &theirs);
                both.push(format!(
                    "{:?} {range:?} and in PDFium {url:?} {start} {length}",
                    links.get_url(i)
                ));
            }
            check("pages: web links", same, &|| {
                format!("{} and in PDFium {count}: {both:?}", links.count_links())
            });
            if same_chars {
                report.counts.links += count;
            }
        }
        _ => panic!("an unknown record {tag:?}"),
    }
}

fn compare(
    reference: &str,
    max_pages: &str,
    file: &Path,
    page_data: Rc<DocPageData>,
) -> Result<Report, String> {
    let output = Command::new(reference)
        .arg(max_pages)
        .arg(file)
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        // It is stopped after a minute.
        return Err(format!("PDFium: {}", output.status));
    }
    let mut words = Words(output.stdout.as_chunks().0.iter());
    let doc = load(
        std::fs::read(file).map_err(|error| error.to_string())?,
        page_data,
    );
    let mut report = Report {
        counts: Counts::default(),
        shown: [0; KINDS.len()],
        lines: Vec::new(),
    };
    let mut page_index = -1;
    let mut text = None;
    let mut same_chars = false;
    let mut at = String::new();
    while let Some(tag) = words.next() {
        match &tag.to_le_bytes() {
            b"none" => {
                report.check("files", doc.is_none(), || "opened only here".into());
            }
            b"done" => {
                report.check("files", doc.is_some(), || "opened only by PDFium".into());
            }
            b"page" => {
                page_index += 1;
                at = format!("page {page_index}");
                text = doc.as_ref().and_then(|doc| load_page(doc, page_index));
                let opened = words.0.as_slice().first() != Some(&[0xff; 4]);
                report.check("pages", opened == text.is_some(), || {
                    format!("{at}: opened by PDFium is {opened}")
                });
                if !opened {
                    words.u();
                    continue;
                }
                match &text {
                    Some(text) => {
                        same_chars = compare_chars(&mut report, &mut words, text, &at);
                    }
                    None => return Ok(report),
                }
            }
            tag => {
                let text = text.as_ref().expect("a page");
                compare_answers(&mut report, &mut words, *tag, text, same_chars, &at);
            }
        }
    }
    Ok(report)
}

/// Asks for everything there is, for damaged files.
fn use_all(data: Vec<u8>, page_data: Rc<DocPageData>) -> usize {
    let Some(doc) = load(data, page_data) else {
        return 0;
    };
    let mut chars = 0;
    for index in 0..doc.get_page_count().min(3) {
        let Some(text) = load_page(&doc, index) else {
            continue;
        };
        let count = text.count_chars();
        chars += count;
        let all = text.get_all_page_text();
        for word in all.split_whitespace().take(3) {
            for start in [Some(0), Some(count / 2), None] {
                let options = FindOptions {
                    match_whole_word: start.is_some(),
                    ..FindOptions::default()
                };
                let mut find = text.find_start(word, options, start);
                let found = (0..100).take_while(|_| find.find_next()).count();
                let _ = (0..found + 1).take_while(|_| find.find_prev()).count();
            }
        }
        for i in 0..count.min(300) {
            let origin = text.get_char_origin(i).expect("a character");
            let at = |v: f32| f64::from(v);
            let _ = text.get_char_index_at_pos(at(origin.x), at(origin.y), 5.0, 5.0);
            let _ = (text.get_char_angle(i), text.get_font_info(i));
            let _ = (text.get_font_weight(i), text.get_stroke_color(i));
        }
        let _ = text.get_rect_array(0, usize::MAX);
        let _ = text.get_rect_array(count / 2, 10);
        let _ = text.get_bounded_text(0.0, 1000.0, 1000.0, 0.0);
        let _ = text.load_web_links();
    }
    chars
}

/// A generator of numbers that are the same each time.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
}

/// A copy with some bytes changed: digits stay digits and letters letters in
/// most cases, so that the file can still be read.
fn damaged(data: &[u8], random: &mut Random) -> Vec<u8> {
    let mut data = data.to_vec();
    for _ in 0..1 + random.below(30) {
        let at = random.below(data.len());
        let Some(byte) = data.get_mut(at) else { break };
        *byte = match (*byte, random.below(4)) {
            (_, 0) => random.below(256) as u8,
            (b'0'..=b'9', _) => b'0' + random.below(10) as u8,
            (b'a'..=b'z' | b'A'..=b'Z', _) => b'A' + random.below(58) as u8,
            (byte, _) => byte ^ 1 << random.below(8),
        };
    }
    if random.below(10) == 0 {
        data.truncate(random.below(data.len()));
    }
    data
}

fn pdf_files(paths: &[String]) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for path in paths.iter().map(PathBuf::from) {
        match std::fs::read_dir(&path) {
            Ok(entries) => files.extend(
                entries
                    .filter_map(|entry| Some(entry.ok()?.path()))
                    .filter(|file| file.extension().is_some_and(|extension| extension == "pdf")),
            ),
            Err(_) => files.push(path),
        }
    }
    files.sort();
    files
}

/// The program, with the page data for each document.
pub fn run(page_data: fn() -> Rc<DocPageData>) -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [reference, number, paths @ ..] = args.as_slice() else {
        eprintln!("corpus <reftext> <max pages> <PDF file or folder>...");
        eprintln!("corpus damage <rounds> <PDF file or folder>...");
        return ExitCode::from(2);
    };
    let files = pdf_files(paths);
    let next = AtomicUsize::new(0);
    let running = AtomicUsize::new(THREADS);
    let bad = AtomicUsize::new(0);
    let chars = AtomicUsize::new(0);
    let total = Mutex::new(Counts::default());
    // What each thread is at, for files that never end.
    let current: Vec<_> = (0..THREADS)
        .map(|_| Mutex::new(None::<(PathBuf, Instant)>))
        .collect();

    let work = |slot: &Mutex<Option<(PathBuf, Instant)>>, file: &Path| {
        *slot.lock().unwrap() = Some((file.to_path_buf(), Instant::now()));
        let name = file.display();
        if reference == "damage" {
            let data = std::fs::read(file).expect("a file");
            let rounds: usize = number.parse().expect("a number of rounds");
            // Big files take as much time as small ones.
            let rounds = rounds.min(1 + rounds * 50_000 / data.len().max(1));
            for round in 0..rounds {
                *slot.lock().unwrap() = Some((file.to_path_buf(), Instant::now()));
                let mut random = Random(0x9e37_79b9_7f4a_7c15 ^ round as u64);
                let data = damaged(&data, &mut random);
                match std::panic::catch_unwind(|| use_all(data, page_data())) {
                    Ok(count) => {
                        chars.fetch_add(count, Ordering::Relaxed);
                    }
                    Err(_) => {
                        println!("{name}: PANIC in round {round}");
                        bad.fetch_add(1, Ordering::Relaxed);
                    }
                }
                total.lock().unwrap().compared[0] += 1;
            }
            return;
        }
        match std::panic::catch_unwind(|| compare(reference, number, file, page_data())) {
            Ok(Ok(report)) => {
                if report.shown.iter().any(|&count| count > 0) {
                    println!("{name}\n{}", report.lines.join("\n"));
                }
                let mut total = total.lock().unwrap();
                for kind in 0..KINDS.len() {
                    total.compared[kind] += report.counts.compared[kind];
                    total.same[kind] += report.counts.same[kind];
                }
                total.links += report.counts.links;
                total.matches += report.counts.matches;
            }
            Ok(Err(error)) => println!("{name}: {error}"),
            Err(_) => {
                println!("{name}: PANIC");
                bad.fetch_add(1, Ordering::Relaxed);
            }
        }
    };
    std::thread::scope(|scope| {
        for slot in &current {
            let (files, next, running, work) = (&files, &next, &running, &work);
            // The size of the main thread's stack.
            let builder = std::thread::Builder::new().stack_size(8 << 20);
            let run = move || {
                while let Some(file) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    work(slot, file);
                    *slot.lock().unwrap() = None;
                }
                running.fetch_sub(1, Ordering::Relaxed);
            };
            builder.spawn_scoped(scope, run).expect("a thread");
        }
        while running.load(Ordering::Relaxed) > 0 {
            std::thread::sleep(Duration::from_millis(50));
            for slot in &current {
                if let Some((file, start)) = &*slot.lock().unwrap()
                    && start.elapsed() > TIMEOUT
                {
                    println!("{}: HANGS", file.display());
                    std::process::exit(1);
                }
            }
        }
    });

    let total = total.into_inner().unwrap();
    let bad = bad.into_inner();
    println!("{} files, {bad} panics", files.len());
    if reference == "damage" {
        println!(
            "{} damaged copies with {} chars",
            total.compared[0],
            chars.into_inner()
        );
        return ExitCode::from(u8::from(bad != 0));
    }
    for (kind, name) in KINDS.iter().enumerate() {
        let (same, compared) = (total.same[kind], total.compared[kind]);
        println!(
            "{name:34} {same:8} of {compared:8} agree, {} do not",
            compared - same
        );
    }
    println!("{} matches and {} web links", total.matches, total.links);
    ExitCode::from(u8::from(bad != 0))
}

fn main() -> ExitCode {
    run(DocPageData::new)
}
