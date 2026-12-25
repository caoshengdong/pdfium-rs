// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Opens every PDF file of a directory, reads the ToUnicode maps, CMaps and
//! encodings of its font dictionaries, and puts the lookups to use.
//!
//! ```text
//! cargo run --release --offline -p pdfium-rs-font --example encodings -- <corpus dir> [seconds per file] [--write-cases <file>] [--check <file>]
//! ```
//!
//! Nothing may panic or take longer than the time limit. A summary says how
//! many of each were read; the exit status is 1 if a file failed.
//!
//! `--write-cases` writes the data of the ToUnicode maps and CMaps, and some
//! damaged copies of each, to a file that tests/data/ref/driver.cpp gives to
//! PDFium's own code. `--check`, with the output of the driver, compares it
//! with what the port gives for the same cases.

use std::collections::HashSet;
use std::ops::AddAssign;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use fontdata::fxft_unicode_from_adobe_name;
use fpdf_font::font_encoding::names;
use fpdf_font::{
    CMap, CMapParser, CodingScheme, FontEncoding, FontGlobals, PdfFontEncoding, ToUnicodeMap,
    char_name_from_predefined_char_set,
};
use fxcrt::ByteString;
use fxcrt::stream::FileAccessStream;
use parser::{Dictionary, Document, Object, ObjectWalker, Stream, StreamAcc};

#[path = "../tests/common/mod.rs"]
mod common;

use common::{Case, Kind, Lcg};

/// How many of each were read, and what came of it.
#[derive(Clone, Copy, Debug, Default)]
struct Counts {
    fonts: usize,
    to_unicode: usize,
    /// ToUnicode maps with at least one entry.
    to_unicode_mapped: usize,
    to_unicode_entries: usize,
    /// Entries whose text is not empty and has no U+FFFD.
    to_unicode_clean: usize,
    /// Entries of a single character that the reverse lookup leads back to a
    /// code with the same character.
    reverse_found: usize,
    embedded_cmaps: usize,
    embedded_cids: usize,
    predefined_names: usize,
    predefined_loaded: usize,
    vertical: usize,
    orderings: usize,
    orderings_known: usize,
    encoding_names: usize,
    encoding_dicts: usize,
    differences: usize,
    differences_known: usize,
}

impl AddAssign for Counts {
    fn add_assign(&mut self, other: Self) {
        self.fonts += other.fonts;
        self.to_unicode += other.to_unicode;
        self.to_unicode_mapped += other.to_unicode_mapped;
        self.to_unicode_entries += other.to_unicode_entries;
        self.to_unicode_clean += other.to_unicode_clean;
        self.reverse_found += other.reverse_found;
        self.embedded_cmaps += other.embedded_cmaps;
        self.embedded_cids += other.embedded_cids;
        self.predefined_names += other.predefined_names;
        self.predefined_loaded += other.predefined_loaded;
        self.vertical += other.vertical;
        self.orderings += other.orderings;
        self.orderings_known += other.orderings_known;
        self.encoding_names += other.encoding_names;
        self.encoding_dicts += other.encoding_dicts;
        self.differences += other.differences;
        self.differences_known += other.differences_known;
    }
}

/// What one file gave.
#[derive(Debug, Default)]
struct Outcome {
    opened: bool,
    counts: Counts,
    cases: Vec<Case>,
}

/// A string that has every byte as the first of a code.
fn all_bytes() -> Vec<u8> {
    (0..=255u8).flat_map(|b| [b, b ^ 0x55, b, 0x40]).collect()
}

fn decoded(stream: &Rc<Stream>) -> Vec<u8> {
    let mut acc = StreamAcc::new(Rc::clone(stream));
    acc.load_all_data_filtered();
    acc.get_span().to_vec()
}

struct Reader {
    seen_dicts: HashSet<u64>,
    seen_streams: HashSet<u64>,
    outcome: Outcome,
}

impl Reader {
    fn read_to_unicode(&mut self, stream: &Rc<Stream>) {
        if !self.seen_streams.insert(stream.key_for_cache()) {
            return;
        }
        let map = ToUnicodeMap::new(Rc::clone(stream));
        let counts = &mut self.outcome.counts;
        counts.to_unicode += 1;
        let codes: Vec<u32> = map.charcodes().collect();
        counts.to_unicode_mapped += !codes.is_empty() as usize;
        counts.to_unicode_entries += codes.len();
        for code in codes {
            let text = map.lookup(code);
            let clean = !text.is_empty() && !text.contains(char::REPLACEMENT_CHARACTER);
            counts.to_unicode_clean += clean as usize;
            let wide = map.lookup_wide(code);
            if let [unicode] = wide[..]
                && let Some(back) = map.reverse_lookup(unicode)
                && map.lookup_wide(back) == wide
            {
                counts.reverse_found += 1;
            }
        }
        // Codes that are not in the map.
        for code in (0..0x10000).step_by(7).chain([0x10000, u32::MAX]) {
            let _ = map.lookup(code);
            let _ = map.reverse_lookup(code);
        }

        let mut case = Case::new(Kind::ToUnicode, decoded(stream));
        case.limit = 0x10110;
        self.outcome.cases.push(case);
    }

    fn use_cmap(&mut self, cmap: &CMap) {
        let counts = &mut self.outcome.counts;
        counts.vertical += cmap.is_vert_writing() as usize;
        let string = all_bytes();
        let mut offset = 0;
        let mut count = 0;
        let mut again = ByteString::new();
        while offset < string.len() {
            let before = offset;
            let charcode = cmap.get_next_char(&string, &mut offset);
            assert!(offset > before);
            count += 1;
            cmap.append_char(&mut again, charcode);
            let _ = cmap.get_char_size(charcode);
            let _ = cmap.cid_from_char_code(charcode);
        }
        assert_eq!(cmap.count_char(&string), count);
        if cmap.get_coding_scheme() == CodingScheme::TwoBytes {
            assert_eq!(again.as_bytes(), string);
        }
    }

    fn read_embedded_cmap(&mut self, stream: &Rc<Stream>) {
        if !self.seen_streams.insert(stream.key_for_cache()) {
            return;
        }
        let data = decoded(stream);
        let cmap = CMap::from_embedded_data(&data);
        self.outcome.counts.embedded_cmaps += 1;
        self.outcome.counts.embedded_cids += (0..0x10000)
            .filter(|&code| cmap.cid_from_char_code(code) != 0)
            .count();
        self.use_cmap(&cmap);

        let mut case = Case::new(Kind::EmbeddedCMap, data);
        case.limit = 0x10010;
        case.strings = vec![all_bytes()];
        self.outcome.cases.push(case);
    }

    fn read_predefined_cmap(&mut self, name: &ByteString) {
        let cmap = FontGlobals::get_instance().get_predefined_cmap(name);
        self.outcome.counts.predefined_names += 1;
        self.outcome.counts.predefined_loaded += cmap.is_loaded() as usize;
        self.use_cmap(&cmap);
        // As `CPDF_CIDFont::GetUnicodeFromCharCode` does it.
        let unicodes = FontGlobals::get_instance().get_cid2unicode_map(cmap.get_charset());
        for code in (0..0x10000).step_by(5) {
            let _ = unicodes.unicode_from_cid(cmap.cid_from_char_code(code));
        }
    }

    /// The encoding of a simple font, read somewhat as
    /// `CPDF_Font::LoadPDFEncoding` does it.
    fn read_encoding(&mut self, encoding: &Object) {
        fn base_encoding(name: &ByteString) -> FontEncoding {
            match name.as_bytes() {
                name if name == names::WIN_ANSI_ENCODING.as_bytes() => FontEncoding::WinAnsi,
                name if name == names::MAC_ROMAN_ENCODING.as_bytes() => FontEncoding::MacRoman,
                name if name == names::MAC_EXPERT_ENCODING.as_bytes() => FontEncoding::MacExpert,
                name if name == names::PDF_DOC_ENCODING.as_bytes() => FontEncoding::PdfDoc,
                _ => FontEncoding::Builtin,
            }
        }

        let counts = &mut self.outcome.counts;
        let mut font_encoding;
        if let Some(dict) = encoding.as_dictionary() {
            counts.encoding_dicts += 1;
            let base = base_encoding(&dict.get_byte_string_for("BaseEncoding"));
            font_encoding = PdfFontEncoding::new(base);
            let mut code: u32 = 0;
            for object in dict
                .get_array_for("Differences")
                .iter()
                .flat_map(|differences| differences.objects())
            {
                match object.get_direct() {
                    Some(Object::Name(name)) => {
                        counts.differences += 1;
                        let unicode = fxft_unicode_from_adobe_name(name.get_string());
                        counts.differences_known += (unicode != 0) as usize;
                        if let Ok(code) = u8::try_from(code) {
                            font_encoding.set_unicode(code, unicode);
                        }
                        code = code.saturating_add(1);
                    }
                    Some(object) => code = object.get_integer() as u32,
                    None => {}
                }
            }
        } else {
            counts.encoding_names += 1;
            let base = base_encoding(&encoding.get_string());
            font_encoding = PdfFontEncoding::new(base);
            for code in 0..=255 {
                let _ = char_name_from_predefined_char_set(base, code);
            }
        }
        for code in 0..=255 {
            let unicode = font_encoding.unicode_from_char_code(code);
            let first = font_encoding.char_code_from_unicode(unicode);
            assert!(first.is_some_and(|first| first <= code as u32));
        }
        let _ = font_encoding.realize();
    }

    fn read_font(&mut self, font: &Rc<Dictionary>) {
        self.outcome.counts.fonts += 1;
        if let Some(stream) = font.get_stream_for("ToUnicode") {
            self.read_to_unicode(&stream);
        }
        match font.get_direct_object_for("Encoding") {
            Some(Object::Stream(stream)) => self.read_embedded_cmap(&stream),
            Some(Object::Name(name)) if font.key_exist("DescendantFonts") => {
                self.read_predefined_cmap(&name.get_string());
            }
            Some(encoding @ (Object::Name(_) | Object::Dictionary(_))) => {
                self.read_encoding(&encoding);
            }
            _ => {}
        }
        if let Some(info) = font.get_dict_for("CIDSystemInfo") {
            let ordering = info.get_byte_string_for("Ordering");
            let charset = CMapParser::charset_from_ordering(&ordering);
            self.outcome.counts.orderings += 1;
            self.outcome.counts.orderings_known += charset.charset().is_some() as usize;
        }
    }

    fn read_object(&mut self, object: Object) {
        let mut walker = ObjectWalker::new(object);
        while let Some(child) = walker.get_next() {
            let Object::Dictionary(dict) = child else {
                continue;
            };
            let is_font = dict.get_name_for("Type") == "Font"
                || ["ToUnicode", "DescendantFonts", "CIDSystemInfo"]
                    .iter()
                    .any(|key| dict.key_exist(*key));
            if is_font
                && self
                    .seen_dicts
                    .insert(Object::from(Rc::clone(&dict)).key_for_cache())
            {
                self.read_font(&dict);
            }
        }
    }
}

fn read_file(path: &Path) -> Outcome {
    let mut reader = Reader {
        seen_dicts: HashSet::new(),
        seen_streams: HashSet::new(),
        outcome: Outcome::default(),
    };
    let Ok(file) = FileAccessStream::create_from_filename(path) else {
        return reader.outcome;
    };
    let doc = Document::new(None, None);
    if doc.load_doc(Rc::new(file), &"".into()).is_err() {
        return reader.outcome;
    }
    reader.outcome.opened = true;
    let last = doc
        .get_parser()
        .map_or(0, |parser| parser.get_last_obj_num());
    // The objects are kept, so that a font is known again by its address.
    let mut objects = Vec::new();
    for objnum in 1..=last.min(200_000) {
        if let Some(object) = doc.get_or_parse_indirect_object(objnum) {
            objects.push(object.clone());
            reader.read_object(object);
        }
    }
    reader.outcome
}

/// The outcome and the time it took, or what went wrong.
fn read_with_limit(path: PathBuf, limit: Duration) -> Result<(Outcome, Duration), &'static str> {
    let (sender, receiver) = mpsc::channel();
    let start = Instant::now();
    let handle = std::thread::Builder::new()
        .name("corpus-file".into())
        .stack_size(8 * 1024 * 1024)
        .spawn(move || {
            let _ = sender.send(read_file(&path));
        })
        .map_err(|_| "NO THREAD")?;
    match receiver.recv_timeout(limit) {
        Ok(outcome) => {
            let elapsed = start.elapsed();
            let _ = handle.join();
            Ok((outcome, elapsed))
        }
        Err(mpsc::RecvTimeoutError::Timeout) => Err("TIMEOUT"),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err("PANIC"),
    }
}

/// Copies of a case with some of its bytes changed, moved or missing.
fn damaged(case: &Case, rng: &mut Lcg, copies: usize) -> Vec<Case> {
    (0..copies)
        .map(|_| {
            let mut case = case.clone();
            case.limit = 0x400;
            for _ in 0..1 + rng.next(6) {
                let len = case.data.len() as u32;
                if len < 2 {
                    break;
                }
                let at = rng.next(len) as usize;
                let end = (at + rng.next(20) as usize).min(len as usize);
                match rng.next(4) {
                    0 => drop(case.data.drain(at..end)),
                    1 => case.data[at] = rng.next(256) as u8,
                    2 => case.data[at] = b"<>[]/% 09af"[rng.next(11) as usize],
                    _ => {
                        let part = case.data[at..end].to_vec();
                        let to = rng.next(len) as usize;
                        case.data.splice(to..to, part);
                    }
                }
            }
            case
        })
        .collect()
}

fn check(cases: &[Case], path: &str) -> bool {
    let reference = match std::fs::read_to_string(path) {
        Ok(reference) => reference,
        Err(error) => {
            println!("cannot read {path}: {error}");
            return false;
        }
    };
    let expected: Vec<&str> = reference.lines().collect();
    let agree = cases
        .iter()
        .zip(&expected)
        .enumerate()
        .filter(|&(i, (case, expected))| {
            let agrees = format!("{:016x}", common::checksum(case)) == **expected;
            if !agrees {
                println!("case {i} differs from PDFium");
            }
            agrees
        })
        .count();
    println!(
        "agree with PDFium:           {agree} of {} cases ({} results)",
        cases.len(),
        expected.len()
    );
    agree == cases.len() && agree == expected.len()
}

fn main() -> ExitCode {
    let mut positional = Vec::new();
    let (mut write_cases, mut check_file) = (None, None);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--write-cases" => write_cases = args.next(),
            "--check" => check_file = args.next(),
            _ => positional.push(arg),
        }
    }
    let Some(dir) = positional.first() else {
        eprintln!(
            "usage: encodings <corpus dir> [seconds per file] [--write-cases <file>] [--check <file>]"
        );
        return ExitCode::from(2);
    };
    let limit = Duration::from_secs(positional.get(1).and_then(|s| s.parse().ok()).unwrap_or(10));
    let mut files: Vec<PathBuf> = match std::fs::read_dir(dir) {
        Ok(entries) => entries
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.is_file())
            .collect(),
        Err(error) => {
            eprintln!("cannot read {dir}: {error}");
            return ExitCode::from(2);
        }
    };
    files.sort();

    let total = files.len();
    let (mut opened, mut failed) = (0, 0);
    let mut counts = Counts::default();
    let mut cases = Vec::new();
    let mut slowest = (Duration::ZERO, String::new());
    for path in files {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        match read_with_limit(path, limit) {
            Ok((outcome, elapsed)) => {
                opened += outcome.opened as usize;
                counts += outcome.counts;
                cases.extend(outcome.cases);
                if elapsed > slowest.0 {
                    slowest = (elapsed, name);
                }
            }
            Err(problem) => {
                println!("{name}: {problem}");
                failed += 1;
            }
        }
    }

    println!("files:                       {total}, {opened} opened, {failed} failed");
    println!("font dictionaries:           {}", counts.fonts);
    println!(
        "ToUnicode maps:              {}, {} with entries",
        counts.to_unicode, counts.to_unicode_mapped
    );
    println!(
        "  entries:                   {}, {} give clean text, {} found in reverse",
        counts.to_unicode_entries, counts.to_unicode_clean, counts.reverse_found
    );
    println!(
        "embedded CMaps:              {}, {} codes with a CID",
        counts.embedded_cmaps, counts.embedded_cids
    );
    println!(
        "names of predefined CMaps:   {}, {} known",
        counts.predefined_names, counts.predefined_loaded
    );
    println!("vertical CMaps:              {}", counts.vertical);
    println!(
        "orderings:                   {}, {} with a table",
        counts.orderings, counts.orderings_known
    );
    println!("encoding names:              {}", counts.encoding_names);
    println!(
        "encoding dictionaries:       {}, {} differences, {} with a Unicode value",
        counts.encoding_dicts, counts.differences, counts.differences_known
    );
    println!(
        "slowest file:                {} ({} ms)",
        slowest.1,
        slowest.0.as_millis()
    );

    let mut agrees = true;
    if write_cases.is_some() || check_file.is_some() {
        let mut rng = Lcg(1);
        let copies: Vec<Case> = cases
            .iter()
            .flat_map(|case| damaged(case, &mut rng, 20))
            .collect();
        cases.extend(copies);
        if let Some(path) = write_cases {
            match std::fs::write(&path, common::to_file(&cases)) {
                Ok(()) => println!(
                    "written:                     {} cases to {path}",
                    cases.len()
                ),
                Err(error) => {
                    println!("cannot write {path}: {error}");
                    agrees = false;
                }
            }
        }
        if let Some(path) = check_file {
            agrees &= check(&cases, &path);
        }
    }
    if failed == 0 && agrees {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
