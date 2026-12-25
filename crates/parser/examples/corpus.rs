// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Opens every PDF file of a directory and compares what the parser says
//! with what the real PDFium said.
//!
//! ```text
//! cargo run --offline -p pdfium-rs-parser --example corpus -- <corpus dir> <reference dir> [seconds per file] [--deep] [--linearized]
//! ```
//!
//! The reference directory has, for each `<name>` in the corpus directory, a
//! file `<name>.json` that starts with `{"error":N}` (PDFium's
//! `FPDF_GetLastError`: 3 is a format error, 4 a password error) or with
//! `{"pages":N,"title":"...",`. Compared are the outcome of opening the
//! file with an empty password, the page count, and the /Title of the
//! information dictionary. Every difference is printed, then a summary. A
//! file that panics, or takes longer than the time limit, counts as a
//! difference. A file without a reference is opened too, to see that it
//! does neither. The exit status is 1 if there is any difference.
//!
//! With `--deep`, every file that opens is also read through: every page
//! dictionary and its index, every indirect object, and the decoded data of
//! every stream. Nothing of that is compared; it is there to show panics
//! and hangs.
//!
//! With `--linearized`, the files are opened the way `FPDFAvail_GetDocument`
//! opens them (`CPDF_Document::LoadLinearizedDoc`, then the main cross
//! reference table), which is not what the reference was made with: a
//! difference then says only that the two ways of opening do not agree.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use fpdf_parser::{Document, Object, ObjectWalker, ParseError, ReadValidator, StreamAcc};
use fxcrt::stream::FileAccessStream;

/// What opening a file gave.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Outcome {
    /// `FPDF_GetLastError` after a failed `FPDF_LoadDocument`.
    Error(u32),
    Opened {
        pages: i32,
        title: String,
    },
}

/// `FPDF_ERR_*` of public/fpdfview.h, as `ProcessParseError` sets them.
fn fpdf_error(error: ParseError) -> u32 {
    match error {
        ParseError::File => 2,
        ParseError::Format => 3,
        ParseError::Password => 4,
        ParseError::Handler => 5,
    }
}

/// The title as the reference program wrote it into its JSON.
fn escape_title(title: &str) -> String {
    let mut out = String::new();
    for c in title.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7F => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}

/// Reads everything that a file has: pages, objects and streams.
fn read_through(doc: &Document) {
    let page_count = doc.get_page_count();
    for i in 0..page_count.min(5000) {
        if let Some(page) = doc.get_page_dictionary(i) {
            let _ = doc.get_page_index(page.get_obj_num());
            let _ = fpdf_parser::get_page_attr(&page, "MediaBox");
            let _ = fpdf_parser::get_page_attr(&page, "Resources");
        }
    }
    let last_obj_num = doc
        .get_parser()
        .map_or(0, |parser| parser.get_last_obj_num());
    for objnum in 1..=last_obj_num.min(200_000) {
        let Some(object) = doc.get_or_parse_indirect_object(objnum) else {
            continue;
        };
        let mut walker = ObjectWalker::new(object);
        while let Some(child) = walker.get_next() {
            if let Object::Stream(stream) = child {
                let mut acc = StreamAcc::new(stream);
                acc.load_all_data_filtered();
                let _ = acc.get_span().len();
                let _ = acc.get_image_decoder();
            }
        }
    }
    let _ = doc.get_user_permissions(true);
    let _ = doc.get_file_identifier();
}

/// What `CPDF_DataAvail::CheckLinearizedData` does once all of the file is
/// there: the main cross reference table of a linearized file is loaded if
/// the trailer of the first page's table points to one.
fn load_main_xref_table(doc: &Document) -> Result<(), ParseError> {
    let Some(parser) = doc.get_parser() else {
        return Ok(());
    };
    if parser.get_linearized_header().is_none() {
        return Ok(());
    }
    let Some(trailer) = parser.get_trailer() else {
        return Err(ParseError::Format);
    };
    match trailer.get_integer_for("Prev") {
        0 => Ok(()),
        prev if prev < 0 => Err(ParseError::Format),
        _ => parser.load_linearized_main_xref_table(),
    }
}

/// What the command line asks for besides the comparison.
#[derive(Clone, Copy, Default)]
struct Options {
    deep: bool,
    linearized: bool,
}

fn open(path: &Path, options: Options) -> Outcome {
    let Ok(file) = FileAccessStream::create_from_filename(path) else {
        return Outcome::Error(fpdf_error(ParseError::File));
    };
    let doc = Document::new(None, None);
    let result = if options.linearized {
        doc.load_linearized_doc(ReadValidator::new(Rc::new(file)), &"".into())
            .and_then(|()| load_main_xref_table(&doc))
    } else {
        doc.load_doc(Rc::new(file), &"".into())
    };
    match result {
        Err(error) => Outcome::Error(fpdf_error(error)),
        Ok(()) => {
            let title = doc
                .get_info()
                .map(|info| info.get_unicode_text_for("Title"))
                .unwrap_or_default();
            let pages = doc.get_page_count();
            if options.deep {
                read_through(&doc);
            }
            Outcome::Opened {
                pages,
                title: escape_title(&title),
            }
        }
    }
}

/// Reads the start of a reference file. The title is kept as it is written,
/// with its escapes.
fn read_reference(path: &Path) -> Option<Outcome> {
    let bytes = std::fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_start();
    if let Some(rest) = text.strip_prefix("{\"error\":") {
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        return Some(Outcome::Error(digits.parse().ok()?));
    }
    let rest = text.strip_prefix("{\"pages\":")?;
    let digits: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '-')
        .collect();
    let pages: i32 = digits.parse().ok()?;
    let rest = rest[digits.len()..].strip_prefix(",\"title\":\"")?;
    let mut title = String::new();
    let mut chars = rest.chars();
    loop {
        match chars.next()? {
            '"' => break,
            '\\' => {
                title.push('\\');
                title.push(chars.next()?);
            }
            c => title.push(c),
        }
    }
    Some(Outcome::Opened { pages, title })
}

enum Run {
    Done(Outcome, Duration),
    Panicked,
    TimedOut,
}

fn run_with_limit(path: PathBuf, limit: Duration, options: Options) -> Run {
    let (sender, receiver) = mpsc::channel();
    let start = Instant::now();
    let handle = std::thread::Builder::new()
        .name("corpus-file".into())
        .stack_size(8 * 1024 * 1024)
        .spawn(move || {
            let outcome = open(&path, options);
            let _ = sender.send(outcome);
        });
    let Ok(handle) = handle else {
        return Run::Panicked;
    };
    match receiver.recv_timeout(limit) {
        Ok(outcome) => {
            let _ = handle.join();
            Run::Done(outcome, start.elapsed())
        }
        Err(mpsc::RecvTimeoutError::Timeout) => Run::TimedOut,
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            let _ = handle.join();
            Run::Panicked
        }
    }
}

fn main() -> ExitCode {
    let mut options = Options::default();
    let mut args = Vec::new();
    for arg in std::env::args() {
        match arg.as_str() {
            "--deep" => options.deep = true,
            "--linearized" => options.linearized = true,
            _ => args.push(arg),
        }
    }
    if args.len() < 3 {
        eprintln!(
            "usage: corpus <corpus dir> <reference dir> [seconds per file] [--deep] [--linearized]"
        );
        return ExitCode::from(2);
    }
    let corpus_dir = PathBuf::from(&args[1]);
    let reference_dir = PathBuf::from(&args[2]);
    let limit = Duration::from_secs(args.get(3).and_then(|s| s.parse().ok()).unwrap_or(5));

    let mut files: Vec<PathBuf> = match std::fs::read_dir(&corpus_dir) {
        Ok(entries) => entries
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.is_file())
            .collect(),
        Err(error) => {
            eprintln!("cannot read {}: {error}", corpus_dir.display());
            return ExitCode::from(2);
        }
    };
    files.sort();

    let mut total = 0;
    let mut no_reference = 0;
    let mut outcome_agrees = 0;
    let mut pages_agree = 0;
    let mut title_agrees = 0;
    let mut all_agree = 0;
    let mut panicked = 0;
    let mut timed_out = 0;
    let mut slowest: (Duration, String) = (Duration::ZERO, String::new());

    for path in files {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let expected = read_reference(&reference_dir.join(format!("{name}.json")));
        total += 1;
        let actual = match run_with_limit(path, limit, options) {
            Run::Done(outcome, elapsed) => {
                if elapsed > slowest.0 {
                    slowest = (elapsed, name.clone());
                }
                outcome
            }
            Run::Panicked => {
                println!("{name}: PANIC");
                panicked += 1;
                continue;
            }
            Run::TimedOut => {
                println!("{name}: TIMEOUT after {} s", limit.as_secs());
                timed_out += 1;
                continue;
            }
        };
        // A file without a reference is still opened, so that a panic or a
        // hang shows.
        let Some(expected) = expected else {
            no_reference += 1;
            continue;
        };
        match (&expected, &actual) {
            (Outcome::Error(e), Outcome::Error(a)) => {
                if e == a {
                    outcome_agrees += 1;
                    pages_agree += 1;
                    title_agrees += 1;
                    all_agree += 1;
                } else {
                    println!("{name}: outcome: PDFium error {e}, here error {a}");
                }
            }
            (
                Outcome::Opened {
                    pages: expected_pages,
                    title: expected_title,
                },
                Outcome::Opened { pages, title },
            ) => {
                outcome_agrees += 1;
                let mut agrees = true;
                if expected_pages == pages {
                    pages_agree += 1;
                } else {
                    agrees = false;
                    println!("{name}: pages: PDFium {expected_pages}, here {pages}");
                }
                if expected_title == title {
                    title_agrees += 1;
                } else {
                    agrees = false;
                    println!("{name}: title: PDFium \"{expected_title}\", here \"{title}\"");
                }
                if agrees {
                    all_agree += 1;
                }
            }
            (Outcome::Error(e), Outcome::Opened { pages, .. }) => {
                println!("{name}: outcome: PDFium error {e}, here opened with {pages} pages");
            }
            (Outcome::Opened { pages, .. }, Outcome::Error(a)) => {
                println!("{name}: outcome: PDFium opened with {pages} pages, here error {a}");
            }
        }
    }

    println!();
    println!("files opened:        {total}");
    println!("files compared:      {}", total - no_reference);
    println!("outcome agrees:      {outcome_agrees}");
    println!("page count agrees:   {pages_agree}");
    println!("title agrees:        {title_agrees}");
    println!("everything agrees:   {all_agree}");
    println!("panics:              {panicked}");
    println!("timeouts:            {timed_out}");
    println!(
        "slowest file:        {} ({} ms)",
        slowest.1,
        slowest.0.as_millis()
    );
    if all_agree + no_reference == total && panicked == 0 && timed_out == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
