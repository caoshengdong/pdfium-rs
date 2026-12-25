// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Creates the font of every font dictionary of the PDF files in some
//! directories, and asks each everything about 257 codes, or about a sample
//! of the codes of a composite font.
//!
//! ```text
//! cargo run --release --offline -p pdfium-rs-font --example fonts -- <corpus dirs> [--seconds <per file>] [--system] [--write-list <file>] [--check <dir>] [-v]
//! ```
//!
//! Nothing may panic or take longer than the time limit. A summary by the
//! type of the fonts says what came of it; the exit status is 1 if a file
//! failed.
//!
//! No installed fonts are used, unless `--system` is given.
//!
//! `--write-list` writes the files and the object numbers of their fonts to a
//! file, for a program that asks PDFium the same questions. `--check`
//! compares its answers, one file `<number>.ref` for each line of the list,
//! with those of the port.

use std::cell::OnceCell;
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use fpdf_font::{Font, FormFactoryIface, FormIface, Type3Char};
use fxcrt::stream::FileAccessStream;
use fxcrt::{ByteString, FloatRect, Matrix};
use fxge::dib::dibitmap::DIBitmap;
use fxge::path::PathPointType;
use fxge::{Face, FontMgr};
use parser::{Dictionary, Document, Object, ObjectWalker, Stream, StreamAcc};

/// A form that knows no more than the `d0` or `d1` its content begins with.
struct WidthForm(Vec<u8>);

impl FormIface for WidthForm {
    fn parse_content_for_type3_char(&mut self, type3_char: &Rc<Type3Char>) {
        let text = String::from_utf8_lossy(&self.0);
        let mut numbers = Vec::new();
        for word in text.split_ascii_whitespace() {
            if let Ok(number) = word.parse::<f32>() {
                numbers.push(number);
                continue;
            }
            let mut data = [0.0; 6];
            let count = if word == "d1" { 6 } else { 2 };
            if (word == "d0" || word == "d1") && numbers.len() >= count {
                data[..count].copy_from_slice(&numbers[numbers.len() - count..]);
                type3_char.initialize_from_stream_data(word == "d0", &data);
            }
            break;
        }
    }

    fn has_page_objects(&self) -> bool {
        true
    }

    fn calc_bounding_box(&self) -> FloatRect {
        FloatRect::default()
    }

    fn get_bitmap_and_matrix_from_sole_image_of_form(&self) -> Option<(Rc<DIBitmap>, Matrix)> {
        None
    }
}

struct WidthFormFactory;

impl FormFactoryIface for WidthFormFactory {
    fn create_form(
        &self,
        _document: &Rc<Document>,
        _page_resources: Option<Rc<Dictionary>>,
        form_stream: Rc<Stream>,
    ) -> Box<dyn FormIface> {
        let mut acc = StreamAcc::new(form_stream);
        acc.load_all_data_filtered();
        Box::new(WidthForm(acc.get_span().to_vec()))
    }
}

/// What was asked of one font: lines of a word and of `key=value` pairs, as
/// the program with the real PDFium writes them.
struct Answers {
    objnum: u32,
    /// The type, and where the font program is from.
    kind: String,
    lines: Vec<String>,
    codes: usize,
    glyphs: usize,
    unicodes: usize,
    outlines: usize,
}

fn bits(value: f32) -> u32 {
    value.to_bits()
}

fn hex(string: &ByteString) -> String {
    // The public functions of PDFium end a name at a NUL.
    string
        .as_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn describe(font: &Font) -> String {
    let type_ = match font {
        Font::Type1(_) => "Type1",
        Font::TrueType(_) => "TrueType",
        Font::Type3(_) => return "Type3".into(),
        Font::Cid(_) => "CID",
        _ => "other",
    };
    let source = if font.is_embedded() {
        "embedded"
    } else if font.is_standard_font() {
        "standard"
    } else {
        "substituted"
    };
    format!("{type_} {source}")
}

fn ask(objnum: u32, font: &Font) -> Answers {
    let mut answers = Answers {
        objnum,
        kind: describe(font),
        lines: Vec::new(),
        codes: 0,
        glyphs: 0,
        unicodes: 0,
        outlines: 0,
    };
    let bbox = font.get_font_bbox();
    let family = if font.has_face() {
        font.get_font().get_family_name()
    } else {
        ByteString::new()
    };
    answers.lines.push(format!(
        "F {objnum} kind={} name={} family={} emb={} flags={:x} weight={} italic={} asc={} \
         desc={} bbox={},{},{},{} vert={} fw={} uc={} data={}",
        match font {
            Font::Type1(_) => '1',
            Font::TrueType(_) => 'T',
            Font::Type3(_) => '3',
            _ => 'C',
        },
        hex(font.get_base_font_name()),
        hex(&family),
        font.is_embedded() as u8,
        font.get_font_flags(),
        font.get_font_weight().unwrap_or(-1),
        font.get_italic_angle(),
        font.get_type_ascent(),
        font.get_type_descent(),
        bbox.left,
        bbox.top,
        bbox.right,
        bbox.bottom,
        font.is_vert_writing() as u8,
        font.has_font_widths() as u8,
        font.is_unicode_compatible() as u8,
        font.get_font().get_font_span().len(),
    ));

    let string: Vec<u8> = (0..512u32).map(|i| (i * 91 + (i >> 5)) as u8).collect();
    let mut line = format!("N {}", font.count_char(&string));
    let mut offset = 0;
    while offset < string.len() {
        let before = offset;
        let _ = write!(line, " {:x}", font.get_next_char(&string, &mut offset));
        assert!(offset > before);
    }
    answers.lines.push(line);

    let cid_font = font.as_cid_font();
    let mut codes: Vec<u32> = (0..=if cid_font.is_some() { 300 } else { 256 }).collect();
    if cid_font.is_some() {
        codes.extend((301..65536).step_by(97));
    }
    answers.codes = codes.len();
    for code in codes {
        let (glyph, vert_glyph) = font.glyph_from_char_code_vert(code);
        let mut line = format!("C {code} g={glyph:x} v={} u=", vert_glyph as u8);
        let unicode = font.unicode_from_char_code_wide(code);
        for c in &unicode {
            let _ = write!(line, "{c:x}.");
        }
        answers.glyphs += (glyph != Face::INVALID_GLYPH_INDEX && glyph != 0) as usize;
        answers.unicodes += !unicode.is_empty() as usize;
        if font.is_type3_font() {
            let _ = write!(line, " w={}", font.get_char_width(code));
            let _ = font.get_char_bbox(code);
            answers.lines.push(line);
            continue;
        }
        let bbox = font.get_char_bbox(code);
        let _ = write!(
            line,
            " w={} b={},{},{},{}",
            font.get_char_width(code),
            bbox.left,
            bbox.top,
            bbox.right,
            bbox.bottom
        );
        if let Some(cid_font) = cid_font {
            let cid = cid_font.cid_from_char_code(code);
            let origin = cid_font.get_vert_origin(cid);
            let _ = write!(
                line,
                " cid={cid} vw={} vo={},{}",
                cid_font.get_vert_width(cid),
                origin.x,
                origin.y
            );
        }
        let list = font.get_char_pos_list(&[code], &[3.0], 1000.0);
        let Some(pos) = list.first() else {
            line.push_str(" p=none");
            answers.lines.push(line);
            continue;
        };
        let [a, b, c, d] = pos.adjust_matrix.map(bits);
        let _ = write!(
            line,
            " p={:x},{:x},{:x},{},{},{},{} pg={:x} m={a:x},{b:x},{c:x},{d:x}",
            bits(pos.origin.x),
            bits(pos.origin.y),
            pos.unicode,
            pos.font_char_width,
            pos.fallback_font_position,
            pos.glyph_adjust as u8,
            pos.is_cid_font as u8,
            pos.glyph_index,
        );
        let drawn_with = match pos.fallback_font_position {
            -1 => Some(font.get_font()),
            position => font.get_font_fallback(position),
        };
        let path =
            drawn_with.and_then(|font| font.load_glyph_path(pos.glyph_index, pos.font_char_width));
        match path {
            None => line.push_str(" path=none"),
            Some(path) => {
                let mut hash = 0xcbf2_9ce4_8422_2325_u64;
                let mut mix = |value: u32| {
                    hash = (hash ^ u64::from(value)).wrapping_mul(0x100_0000_01b3);
                };
                for point in path.points() {
                    mix(bits(point.point.x));
                    mix(bits(point.point.y));
                    let type_ = match point.type_ {
                        PathPointType::Line => 0,
                        PathPointType::Bezier => 1,
                        PathPointType::Move => 2,
                    };
                    mix(type_ * 2 + point.close_figure as u32);
                }
                answers.outlines += !path.points().is_empty() as usize;
                let _ = write!(line, " path={},{hash:x}", path.points().len());
            }
        }
        answers.lines.push(line);
    }

    let mut line = String::from("R");
    let more = [
        0x391, 0x3b1, 0x2013, 0x2019, 0x2022, 0x20ac, 0x3042, 0x4e00, 0x4e2d, 0xac00, 0xf041,
        0xfb01, 0xfffd, 0x10000,
    ];
    for unicode in (0x20..0x180).chain(more) {
        let code = font.char_code_from_unicode(unicode);
        let _ = write!(line, " {:x}", code.unwrap_or(u32::MAX));
    }
    answers.lines.push(line);
    let _ = font.get_string_width(&string);
    answers
}

#[derive(Default)]
struct Outcome {
    opened: bool,
    /// Those of indirect objects first, in order.
    fonts: Vec<Answers>,
    refused: usize,
}

fn is_font(dict: &Dictionary) -> bool {
    dict.get_name_for("Type") == "Font"
        || dict.key_exist("DescendantFonts")
        || ["Type0", "Type1", "TrueType", "Type3", "MMType1"]
            .iter()
            .any(|subtype| dict.get_name_for("Subtype") == *subtype && dict.key_exist("BaseFont"))
}

/// With `only_indirect` the font dictionaries that are not objects of their
/// own are left out. They have no number to ask PDFium for them. And what is
/// asked of the built-in fonts with variations depends on what was asked
/// before, here as in PDFium: a face keeps the variation it was last set to.
fn read_file(path: &Path, font_mgr: &Rc<FontMgr>, only_indirect: bool) -> Outcome {
    let mut outcome = Outcome::default();
    let Ok(file) = FileAccessStream::create_from_filename(path) else {
        return outcome;
    };
    let doc = Document::new(None, None);
    if doc.load_doc(Rc::new(file), &"".into()).is_err() {
        return outcome;
    }
    outcome.opened = true;
    let last = doc
        .get_parser()
        .map_or(0, |parser| parser.get_last_obj_num());
    // The objects are kept, so that a font is known again by its address.
    let mut objects = Vec::new();
    let mut seen = HashSet::new();
    let mut fonts = Vec::new();
    for objnum in 1..=last.min(200_000) {
        let Some(object) = doc.get_or_parse_indirect_object(objnum) else {
            continue;
        };
        if let Object::Dictionary(dict) = &object
            && is_font(dict)
            && seen.insert(object.key_for_cache())
        {
            fonts.push((objnum, Rc::clone(dict)));
        }
        objects.push(object);
    }
    for object in objects.iter().filter(|_| !only_indirect) {
        let mut walker = ObjectWalker::new(object.clone());
        while let Some(child) = walker.get_next() {
            if let Object::Dictionary(dict) = &child
                && is_font(dict)
                && seen.insert(child.key_for_cache())
            {
                fonts.push((0, Rc::clone(dict)));
            }
        }
    }
    // As PDFium does, this keeps the fonts as long as the document.
    let mut kept = Vec::new();
    for (objnum, dict) in fonts {
        match Font::create(Some(&doc), dict, font_mgr, Some(Rc::new(WidthFormFactory))) {
            Some(font) => {
                outcome.fonts.push(ask(objnum, &font));
                kept.push(font);
            }
            None => outcome.refused += 1,
        }
    }
    for font in &kept {
        font.will_be_destroyed();
    }
    outcome
}

type Report = (usize, Duration, Option<Outcome>);

/// Reads the files from `first` on. A panic is caught; the file that takes
/// too long is left to its thread by the caller.
fn read_files(
    files: Vec<PathBuf>,
    first: usize,
    system: bool,
    only_indirect: bool,
    sender: mpsc::Sender<Report>,
) {
    let font_mgr = OnceCell::new();
    for (i, path) in files.iter().enumerate().skip(first) {
        let start = Instant::now();
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let font_mgr = font_mgr.get_or_init(|| {
                let no_paths: &[PathBuf] = &[];
                Rc::new(FontMgr::with_system_fonts((!system).then_some(no_paths)))
            });
            read_file(path, font_mgr, only_indirect)
        }));
        if sender.send((i, start.elapsed(), outcome.ok())).is_err() {
            return;
        }
    }
}

/// How many fonts and values of one kind are the same as those of PDFium.
#[derive(Default)]
struct Agreement {
    fonts: usize,
    same_fonts: usize,
    /// By key: how many are the same, of how many.
    values: BTreeMap<String, (usize, usize)>,
}

fn compare(
    file: &str,
    fonts: &[Answers],
    reference: &str,
    verbose: bool,
    agreements: &mut BTreeMap<String, Agreement>,
) {
    let mut expected: BTreeMap<u32, Vec<&str>> = BTreeMap::new();
    let mut objnum = 0;
    for line in reference.lines() {
        if let Some(rest) = line.strip_prefix("F ") {
            objnum = rest
                .split(' ')
                .next()
                .and_then(|number| number.parse().ok())
                .unwrap_or(0);
        }
        expected.entry(objnum).or_default().push(line);
    }
    for font in fonts.iter().filter(|font| font.objnum != 0) {
        let agreement = agreements.entry(font.kind.clone()).or_default();
        agreement.fonts += 1;
        let no_lines = Vec::new();
        let lines = expected.get(&font.objnum).unwrap_or(&no_lines);
        let mut same = lines.len() == font.lines.len();
        if !same {
            println!(
                "{file} {}: {} lines, PDFium has {}",
                font.objnum,
                font.lines.len(),
                lines.len()
            );
        }
        for (ours, theirs) in font.lines.iter().zip(lines) {
            let kind = &ours[..1];
            // Until shortly before the version that is ported, 0 stood for
            // no code in a composite font.
            let none_is_zero = kind == "R" && font.kind.starts_with("CID");
            let normalized = |line: &str| match none_is_zero {
                true => line.replace(" ffffffff", " 0"),
                false => line.to_string(),
            };
            let (ours, theirs) = (&normalized(ours), &normalized(theirs));
            if kind == "N" || kind == "R" {
                let value = agreement.values.entry(kind.into()).or_default();
                value.0 += (ours == theirs) as usize;
                value.1 += 1;
                same &= ours == theirs;
                if ours != theirs && verbose {
                    let differ = ours
                        .split(' ')
                        .zip(theirs.split(' '))
                        .enumerate()
                        .filter(|(_, (a, b))| a != b)
                        .take(8);
                    println!(
                        "{file} {} {kind}: {:?}",
                        font.objnum,
                        differ.collect::<Vec<_>>()
                    );
                }
                continue;
            }
            // PDFium has one key more, of the glyph of CoreText.
            let theirs: BTreeMap<&str, &str> = theirs
                .split(' ')
                .filter_map(|word| word.split_once('='))
                .collect();
            let mut differ = String::new();
            for (key, value) in ours.split(' ').filter_map(|word| word.split_once('=')) {
                let their_value = theirs.get(key).copied().unwrap_or("missing");
                let entry = agreement.values.entry(format!("{kind} {key}")).or_default();
                entry.0 += (value == their_value) as usize;
                entry.1 += 1;
                if value != their_value {
                    let _ = write!(differ, " {key}={value}/{their_value}");
                }
            }
            if !differ.is_empty() {
                same = false;
                if verbose {
                    let what: String = ours.split(' ').take(2).collect::<Vec<_>>().join(" ");
                    println!("{file} {} [{}] {what}:{differ}", font.objnum, font.kind);
                }
            }
        }
        agreement.same_fonts += same as usize;
    }
}

fn main() -> ExitCode {
    let mut dirs = Vec::new();
    let (mut write_list, mut check) = (None, None);
    let (mut system, mut verbose) = (false, false);
    let mut limit = Duration::from_secs(10);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--write-list" => write_list = args.next(),
            "--check" => check = args.next().map(PathBuf::from),
            "--system" => system = true,
            "-v" => verbose = true,
            "--seconds" => {
                let seconds = args.next().and_then(|seconds| seconds.parse().ok());
                limit = Duration::from_secs(seconds.unwrap_or(10));
            }
            _ => dirs.push(arg),
        }
    }
    let mut files: Vec<PathBuf> = Vec::new();
    for dir in &dirs {
        let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.is_file())
            .collect();
        paths.sort();
        files.extend(paths);
    }
    if files.is_empty() {
        eprintln!(
            "usage: fonts <corpus dirs> [--seconds <per file>] [--system] [--write-list <file>] \
             [--check <dir>] [-v]"
        );
        return ExitCode::from(2);
    }

    let total = files.len();
    let mut next = 0;
    let (mut opened, mut failed, mut refused) = (0, 0, 0);
    let mut slowest = (Duration::ZERO, 0);
    let mut kinds: BTreeMap<String, [usize; 5]> = BTreeMap::new();
    let mut agreements = BTreeMap::new();
    let mut list = String::new();
    while next < total {
        let (sender, receiver) = mpsc::channel();
        let (paths, first) = (files.clone(), next);
        let only_indirect = check.is_some();
        let started = std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(move || read_files(paths, first, system, only_indirect, sender));
        if started.is_err() {
            eprintln!("no thread");
            return ExitCode::FAILURE;
        }
        while next < total {
            let name = files[next].display().to_string();
            next += 1;
            let _ = write!(list, "{name}\t");
            let Ok((number, elapsed, outcome)) = receiver.recv_timeout(limit) else {
                println!("{name}: TIMEOUT");
                failed += 1;
                list.push('\n');
                break;
            };
            slowest = slowest.max((elapsed, number));
            let Some(outcome) = outcome else {
                println!("{name}: PANIC");
                failed += 1;
                list.push('\n');
                continue;
            };
            opened += outcome.opened as usize;
            refused += outcome.refused;
            for font in &outcome.fonts {
                let counts = kinds.entry(font.kind.clone()).or_default();
                let more = [1, font.codes, font.glyphs, font.unicodes, font.outlines];
                for (count, more) in counts.iter_mut().zip(more) {
                    *count += more;
                }
                if font.objnum != 0 {
                    let _ = write!(list, "{} ", font.objnum);
                }
            }
            list.push('\n');
            if let Some(dir) = &check {
                match std::fs::read_to_string(dir.join(format!("{number}.ref"))) {
                    Ok(reference) => {
                        let file = files[number].file_name().unwrap_or_default();
                        compare(
                            &file.to_string_lossy(),
                            &outcome.fonts,
                            &reference,
                            verbose,
                            &mut agreements,
                        );
                    }
                    Err(error) => println!("{name}: no reference: {error}"),
                }
            }
        }
    }
    if let Some(path) = write_list
        && let Err(error) = std::fs::write(&path, list)
    {
        eprintln!("cannot write {path}: {error}");
        return ExitCode::FAILURE;
    }

    println!("files: {total}, opened: {opened}, failed: {failed}, fonts refused: {refused}");
    println!(
        "slowest: {:.0?} {}",
        slowest.0,
        files[slowest.1].file_name().unwrap_or_default().display()
    );
    println!(
        "{:<22}{:>7}{:>9}{:>9}{:>9}{:>9}",
        "", "fonts", "codes", "glyphs", "unicode", "outlines"
    );
    for (kind, [fonts, codes, glyphs, unicodes, outlines]) in &kinds {
        println!("{kind:<22}{fonts:>7}{codes:>9}{glyphs:>9}{unicodes:>9}{outlines:>9}");
    }
    for (kind, agreement) in &agreements {
        println!(
            "\n{kind}: {} of {} fonts agree with PDFium in everything",
            agreement.same_fonts, agreement.fonts
        );
        for (key, (same, of)) in &agreement.values {
            println!("  {key:<10}{same:>8} of {of:>8}");
        }
    }
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
