// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Glyphs that the instructions of their font, or the hints of a CFF font, fit
//! to the pixel grid.
//!
//! `tests/data/hinted.c` loads them with FreeType, and
//! `tests/data/make_reference.sh` keeps checksums of what it gives in
//! `tests/data/hinting.txt`: for two fonts with random instructions that
//! `common` makes, and for fonts of macOS, which are left out where they are
//! missing or of another version.

mod common;

use std::rc::Rc;
use std::time::{Duration, Instant};

use common::{HintingPrograms, Random, hinting_font, push, random_program, random_programs};
use face::{DropOutMode, Face, FixedMatrix, Glyph, PointTag};

fn open(data: impl Into<face::FaceData>) -> Face {
    Face::new(data, 0, common::unicode_from_name).expect("a font")
}

/// The checksum of a glyph as hinted.c makes it.
fn add_glyph(mut hash: u32, glyph: Option<&Glyph>) -> u32 {
    let mut add = |value: i64| hash = common::fnv_step(hash, &(value as u32).to_le_bytes());
    let Some(glyph) = glyph else {
        add(-1);
        return hash;
    };
    let m = &glyph.metrics;
    for value in [m.hori_advance, m.hori_bearing_x, m.hori_bearing_y, m.width, m.height] {
        add(value);
    }
    add(i64::from(glyph.has_overlaps));
    let outline = &glyph.outline;
    for (point, tag) in outline.points.iter().zip(&outline.tags) {
        add(point.x);
        add(point.y);
        add(i64::from(*tag == PointTag::On));
    }
    for (i, &end) in outline.contours.iter().enumerate() {
        add(match glyph.drop_out_modes.get(i).copied().unwrap_or_default() {
            DropOutMode::SimpleWithStubs => 0,
            DropOutMode::Simple => 1,
            DropOutMode::None => 2,
            DropOutMode::SmartWithStubs => 4,
            DropOutMode::Smart => 5,
        });
        add(end as i64);
    }
    hash
}

/// What hinted.c prints for a line of its table.
fn hinted_line(face: &Face, line: &str) -> String {
    let numbers: Vec<i64> = line.split(' ').take(7).map(|n| n.parse().expect("a number")).collect();
    let [width, height, xx, xy, yx, yy, pedantic] = numbers[..] else {
        panic!("{line}");
    };
    let matrix = FixedMatrix { xx, xy, yx, yy };
    let count = face.get_glyph_count() as usize;
    let mut hash = common::fnv(&[]);
    let (mut loaded, mut errors) = (0, 0);
    for glyph_index in (0..count).step_by(count.div_ceil(1000)) {
        let glyph =
            face.load_glyph_hinted(glyph_index as u32, width as u32, height as u32, Some(&matrix), pedantic != 0);
        loaded += 1;
        errors += i32::from(glyph.is_none());
        hash = add_glyph(hash, glyph.as_ref());
    }
    let config: Vec<String> = numbers.iter().map(i64::to_string).collect();
    format!("{} {loaded} {errors} {hash:08x}", config.join(" "))
}

#[test]
fn hinted_glyphs_agree_with_freetype() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let reference = std::fs::read_to_string(root.join("tests/data/hinting.txt")).expect("hinting.txt");
    let mut made: Vec<(&str, Vec<u8>)> = common::hinting_fonts();
    made.extend(common::synthetic_fonts());
    let mut fonts = 0;
    let mut lines = 0;
    let mut different = Vec::new();
    for section in reference.split("font\t").skip(1) {
        let (font, configs) = section.split_once('\n').expect("a line");
        let fields: Vec<&str> = font.split('\t').collect();
        let [key, index, size, checksum, path] = fields[..] else {
            panic!("font line: {font}");
        };
        let data: Vec<u8> = if path == "-" {
            let name = if key == "synthetic-cff" { "synthetic.otf".to_owned() } else { format!("{key}.ttf") };
            made.iter().find(|font| font.0 == name).expect("a font made here").1.clone()
        } else if let Ok(data) = std::fs::read(root.join(path)) {
            data
        } else {
            println!("{key}: left out, {path} is not here");
            continue;
        };
        if data.len().to_string() != size || format!("{:08x}", common::fnv(&data)) != checksum {
            assert_ne!(path, "-", "{key} has changed: run tests/data/make_reference.sh");
            println!("{key}: left out, {path} is another version of the font");
            continue;
        }
        let index = index.parse().expect("face index");
        let face = Face::new(data, index, common::unicode_from_name).expect("a font");
        fonts += 1;
        for line in configs.lines() {
            lines += 1;
            let ours = hinted_line(&face, line);
            if ours != line {
                different.push(format!("{key}: {ours}\n  FreeType: {line}"));
            }
        }
    }
    println!("{fonts} fonts, {lines} sizes");
    assert!(fonts >= 5);
    assert!(different.is_empty(), "{}", different.join("\n"));
}

/// Loads all glyphs at a size. Gives how many of them can be.
fn load_all(face: &Face, size: u32, pedantic: bool) -> usize {
    (0..face.get_glyph_count() as u32)
        .filter(|&glyph_index| face.load_glyph_hinted(glyph_index, size, size, None, pedantic).is_some())
        .count()
}

#[test]
fn damaged_programs() {
    let mut random = Random(0x0BAD_C0DE_0BAD_C0DE);
    let mut programs = random_programs(0x1111_2222_3333_4444, 40);
    let start = Instant::now();
    let rounds = 6000;
    let mut loaded = 0;
    for round in 0..rounds {
        let mut damaged = programs.clone();
        let mut damage = |program: &mut Vec<u8>, changes: usize| {
            for _ in 0..changes {
                let at = random.below(program.len());
                match random.below(4) {
                    0 => program[at] = random.next() as u8,
                    1 => program[at] ^= 1 << random.below(8),
                    2 => {
                        program.remove(at);
                    }
                    _ => program.insert(at, random.next() as u8),
                }
                if program.is_empty() {
                    return;
                }
            }
        };
        match round % 3 {
            0 => damage(&mut damaged.font, 2),
            1 => damage(&mut damaged.control_value, 2),
            _ => {}
        }
        for glyph in &mut damaged.glyphs {
            damage(glyph, 1 + round % 4);
        }
        let face = open(hinting_font("Face Test", &damaged));
        loaded += load_all(&face, [64, 13, 1, 2000][round % 4], round % 5 == 0);
        // Other programs to damage now and then.
        if round % 50 == 49 {
            programs = random_programs(round as u64 + 1, 40);
        }
    }
    let all = rounds * 41;
    println!("{loaded} of {all} glyphs loaded in {:.1?}", start.elapsed());
    assert!(loaded > all / 8 && loaded < all);
    assert!(start.elapsed() < Duration::from_secs(300));
}

#[test]
fn programs_of_random_bytes() {
    let mut random = Random(0xFEED_FACE_0123_4567);
    let mut bytes = |count: usize| -> Vec<u8> {
        // Numbers first, so that there is something on the stack.
        let values: Vec<i32> = (0..40).map(|_| random.range(-2, 20)).collect();
        let mut program = push(&values);
        program.extend((0..count).map(|_| random.next() as u8));
        program
    };
    for size in [3, 64, 65535] {
        for _ in 0..40 {
            let glyphs = (0..60).map(|_| bytes(60)).collect();
            let programs = HintingPrograms { font: Vec::new(), control_value: Vec::new(), glyphs };
            load_all(&open(hinting_font("Face Test", &programs)), size, size == 64);
        }
        for _ in 0..200 {
            let programs = HintingPrograms { font: bytes(30), control_value: bytes(30), glyphs: vec![bytes(30)] };
            load_all(&open(hinting_font("Face Test", &programs)), size, size == 64);
        }
    }
}

/// Programs that never end must give up soon.
#[test]
fn endless_programs() {
    // PUSHW[0] -3; JMPR
    let jump = vec![0xB8, 0xFF, 0xFD, 0x1C];
    // FDEF 0: calls function 0 again.
    let recursive = [push(&[0]), vec![0x2C], push(&[0]), vec![0x2B, 0x2D]].concat();
    // FDEF 0: calls function 1 30000 times, and that moves all points.
    let nested = [
        push(&[0]),
        vec![0x2C],
        push(&[30000, 1]),
        vec![0x2A, 0x2D],
        push(&[1]),
        vec![0x2C],
        push(&[1]),
        vec![0x36, 0x30, 0x2D],
    ]
    .concat();
    let call = [push(&[0]), vec![0x2B]].concat();
    let loop_call = [push(&[30000, 0]), vec![0x2A]].concat();
    let start = Instant::now();
    for (font, control_value, glyph) in [
        (vec![0x00], vec![], jump.clone()),
        (vec![], jump.clone(), vec![0x00]),
        (jump, vec![], vec![0x00]),
        (recursive.clone(), vec![], call.clone()),
        (recursive, call.clone(), vec![0x00]),
        (nested.clone(), vec![], call),
        (nested, vec![], loop_call),
    ] {
        let programs = HintingPrograms { font, control_value, glyphs: vec![glyph; 200] };
        let face = open(hinting_font("Face Test", &programs));
        assert!(face.load_glyph_hinted(1, 64, 64, None, true).is_none());
        load_all(&face, 64, true);
        load_all(&open(hinting_font("Face Test", &programs)), 64, false);
    }
    let elapsed = start.elapsed();
    println!("{elapsed:.1?}");
    assert!(elapsed < Duration::from_secs(60), "{elapsed:?}");
}

/// The same glyph is the same whatever was loaded before it.
#[test]
fn glyphs_do_not_depend_on_each_other() {
    let data: Rc<[u8]> = hinting_font("Face Test", &random_programs(77, 300)).into();
    let face = open(data.clone());
    for glyph_index in (0..301).rev() {
        let _ = face.load_glyph_hinted(glyph_index, 20, 20, None, false);
        let alone = open(data.clone()).load_glyph_hinted(glyph_index, 64, 64, None, false);
        let after = face.load_glyph_hinted(glyph_index, 64, 64, None, false);
        let points = |glyph: Option<Glyph>| glyph.map(|glyph| glyph.outline.points);
        assert_eq!(points(alone), points(after), "{glyph_index}");
    }
}

/// CFF fonts whose hints are damaged, or anything else of them, give glyphs or
/// none, and in little time.
#[test]
fn damaged_cff_hints() {
    let font = common::synthetic_opentype();
    let tables = usize::from(font[5]);
    let cff = (0..tables).map(|i| &font[12 + 16 * i..28 + 16 * i]).find(|table| &table[..4] == b"CFF ");
    let number = |at: usize| u32::from_be_bytes(cff.expect("a CFF table")[at..at + 4].try_into().unwrap()) as usize;
    let (start, len) = (number(8), number(12));
    let mut random = Random(9);
    let mut loaded = 0;
    for _ in 0..150 {
        let mut damaged = font.clone();
        for _ in 0..1 + random.below(12) {
            // Half of them in the first bytes and the Private DICT, which is
            // near the end or the beginning in all fonts.
            let at = match random.below(4) {
                0 => random.below(600),
                1 => len - 1 - random.below(600),
                _ => random.below(len),
            };
            damaged[start + at] = random.below(256) as u8;
        }
        let Some(face) = Face::new(damaged, 0, common::unicode_from_name) else { continue };
        loaded += load_all(&face, 64, true) + load_all(&face, 9, false);
    }
    assert!(loaded > 1000, "{loaded}");
}

/// Hinting leaves what the other ways of loading a glyph give as it was.
#[test]
fn unhinted_glyphs_stay() {
    let mut random = Random(5);
    let programs =
        HintingPrograms { glyphs: (0..50).map(|_| random_program(&mut random, 6)).collect(), ..Default::default() };
    let face = open(hinting_font("Face Test", &programs));
    let before: Vec<_> = (0..51).map(|g| face.load_glyph_scaled(g, 64, 64, None).map(|g| g.outline.points)).collect();
    load_all(&face, 64, false);
    let after: Vec<_> = (0..51).map(|g| face.load_glyph_scaled(g, 64, 64, None).map(|g| g.outline.points)).collect();
    assert_eq!(before, after);

    // A font without instructions is only fitted by its advance.
    let plain = common::synthetic_truetype();
    let face = open(plain);
    let scaled = face.load_glyph_scaled(1, 64, 64, None).expect("a glyph");
    let hinted = face.load_glyph_hinted(1, 64, 64, None, true).expect("a glyph");
    assert_eq!(scaled.outline.points, hinted.outline.points);
    assert_eq!(hinted.metrics.hori_advance % 64, 0);
}
