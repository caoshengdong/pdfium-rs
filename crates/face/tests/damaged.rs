// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Damaged fonts: cut short, and with bytes changed at random. Fonts in PDF
//! files are often broken; whatever the bytes are, opening a font and
//! asking it everything must neither panic nor take forever.

mod common;

use std::rc::Rc;
use std::time::{Duration, Instant};

use face::{Face, FontEncoding};

/// xorshift64*: the same damage on every run.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { (self.next() % n as u64) as usize }
    }
}

/// Asks a face everything `CFX_Face` asks. Gives 1 if the font opened.
fn exercise(data: Rc<[u8]>, face_index: u32) -> usize {
    let Some(face) = Face::new(data, face_index, common::unicode_from_name) else {
        return 0;
    };
    let _ = (
        face.get_num_faces(),
        face.get_font_format(),
        face.is_tt_ot(),
        face.is_scalable(),
        face.is_fixed_width(),
        face.has_glyph_names(),
        face.is_tricky(),
        face.is_bold(),
        face.is_italic(),
        face.is_cid_keyed(),
        face.has_multiple_masters(),
        face.get_family_name(),
        face.get_style_name(),
        face.get_postscript_name(),
        face.get_units_per_em(),
        face.get_ascender(),
        face.get_descender(),
        face.get_height(),
        face.get_underline_position(),
        face.get_underline_thickness(),
        face.get_bbox(),
        face.get_os2(),
        face.get_os2_panose(),
        face.get_os2_unicode_range(),
        face.get_os2_code_page_range(),
        face.get_fs_type_flags(),
        face.can_embed(),
        face.em_adjust(i32::MAX),
        face.em_adjust(i32::MIN),
    );
    for tag in [0, u32::from_be_bytes(*b"head"), u32::from_be_bytes(*b"cmap"), u32::from_be_bytes(*b"glyf"), 0xFFFF_FFFF] {
        let _ = face.get_sfnt_table(tag);
    }

    // Character maps.
    let codes = [0u32, 1, 0x20, 0x41, 0x7F, 0xA0, 0xFF, 0x100, 0x2022, 0x4E00, 0xF020, 0xFFFF, 0x10000, 0x1F600, u32::MAX];
    for index in 0..face.get_char_map_count() {
        let _ = (
            face.get_char_map_id_pair_by_index(index),
            face.get_char_map_platform_id_by_index(index),
            face.get_char_map_encoding_id_by_index(index),
            face.get_char_map_encoding_by_index(index),
        );
        if !face.set_char_map(Some(index)) {
            continue;
        }
        for code in codes {
            let glyph = face.get_char_index(code);
            assert!(glyph == 0 || glyph < face.get_glyph_count() as u32);
            let _ = face.get_next_char(code);
        }
        for code in 0..0x300 {
            let _ = face.get_char_index(code);
        }
        // The codes in order, as far as 3000 of them.
        let (mut code, mut glyph) = face.get_first_char();
        let mut count = 0;
        while glyph != 0 && count < 3000 {
            let (next_code, next_glyph) = face.get_next_char(code);
            assert!(next_glyph == 0 || next_code > code, "the codes of a character map go up");
            (code, glyph) = (next_code, next_glyph);
            count += 1;
        }
        let _ = face.get_char_codes_and_indices(0xFF);
    }
    for encoding in [
        FontEncoding::Unicode,
        FontEncoding::Symbol,
        FontEncoding::AppleRoman,
        FontEncoding::AdobeStandard,
        FontEncoding::AdobeExpert,
        FontEncoding::AdobeCustom,
        FontEncoding::Latin1,
        FontEncoding::None,
    ] {
        face.select_char_map(encoding);
        let _ = face.get_current_char_map_encoding();
    }
    face.set_char_map(None);
    face.set_char_map(Some(usize::MAX));

    // Glyphs: the first 200, some from all over the font, and some the
    // font does not have.
    let count = face.get_glyph_count().max(0) as u32;
    let step = (count / 100).max(1);
    let glyphs: Vec<u32> = (0..count.min(200))
        .chain((200..count).step_by(step as usize))
        .chain([count, count.wrapping_add(1), 0xFFFF, 0x10000, u32::MAX])
        .collect();
    for &glyph_index in &glyphs {
        let _ = face.get_glyph_name(glyph_index);
        if let Some(name) = face.glyph_name(glyph_index) {
            let _ = face.get_name_index(name);
        }
        if let Some(glyph) = face.load_glyph(glyph_index) {
            assert_eq!(glyph.outline.points.len(), glyph.outline.tags.len());
            let _ = (glyph.outline.segments(), face.get_glyph_tt_width(&glyph), face.get_glyph_bbox(&glyph));
        }
        let _ = (
            face.get_glyph_width(glyph_index, 0, 0, false),
            face.get_font_glyph_bbox(glyph_index),
            face.get_char_bbox(glyph_index),
        );
        if glyph_index % 4 == 0 {
            let _ = face.load_glyph_outline(glyph_index, 0, false, 0);
            let _ = face.load_glyph_outline(glyph_index, -21, false, 106);
            let _ = face.load_glyph_outline(glyph_index, 58, true, i64::MAX);
            let _ = face.load_glyph_scaled(glyph_index, u32::MAX, 0, None);
        }
    }
    let _ = face.get_name_index(b"A");
    let _ = face.get_name_index(b"");

    // Multiple master designs.
    if let Some(mm) = face.get_mm_var() {
        assert!(mm.axis.len() <= 4);
        for coords in [&[][..], &[400], &[400, 500], &[i64::MIN, i64::MAX], &[0, 0, 0, 0, 0, 0]] {
            face.set_mm_design_coordinates(coords);
            let _ = (face.get_mm_weight_vector(), face.get_mm_bbox(), face.get_mm_private(b"StdVW"));
            for &glyph_index in glyphs.iter().take(12) {
                let _ = face.load_glyph(glyph_index);
            }
        }
        for (dest_width, weight) in [(0, 0), (500, 400), (i32::MAX, i32::MIN), (-1, 1)] {
            let _ = face.get_glyph_width(36, dest_width, weight, true);
        }
    }
    1
}

/// `FACE_DAMAGE_SCALE=n` in the environment makes n times the damaged
/// copies, other ones than without it: for a longer search.
fn scale() -> usize {
    std::env::var("FACE_DAMAGE_SCALE").ok().and_then(|s| s.parse().ok()).unwrap_or(1).max(1)
}

/// Damages a font in `rounds` ways and asks each copy everything. Gives how
/// many copies were made and how many still opened.
fn damage(name: &str, data: &[u8], face_index: u32, rounds: usize, random: &mut Random) -> (usize, usize) {
    let scale = scale();
    let rounds = rounds * scale;
    if scale > 1 {
        random.0 ^= scale as u64;
    }
    let start = Instant::now();
    let mut made = 0;
    let mut opened = 0;
    let mut run = |copy: Vec<u8>| {
        made += 1;
        opened += exercise(copy.into(), face_index);
    };

    // Cut short: every length of the first bytes, then lengths all over
    // the file, then just before its end.
    let len = data.len();
    let mut lengths: Vec<usize> = (0..len.min(48)).collect();
    lengths.extend((0..rounds).map(|_| random.below(len)));
    lengths.extend((1..=8).map(|n| len.saturating_sub(n)));
    for length in lengths {
        run(data[..length].to_vec());
    }

    // The tables at the start of a font say where everything else is:
    // most of the damage goes there.
    for round in 0..rounds * 3 {
        let mut copy = data.to_vec();
        let window = match round % 4 {
            0 => len.min(64),
            1 => len.min(1024),
            2 => len.min(16 * 1024),
            _ => len,
        };
        let changes = 1 + random.below(if round % 3 == 0 { 1 } else { 12 });
        for _ in 0..changes {
            let at = random.below(window);
            copy[at] = match random.below(6) {
                0 => 0,
                1 => 0xFF,
                2 => copy[at] ^ (1 << random.below(8)),
                3 => copy[at].wrapping_add(1),
                4 => 0x80,
                _ => random.next() as u8,
            };
        }
        run(copy);
    }

    // A stretch overwritten, a stretch taken out, a stretch doubled.
    for round in 0..rounds {
        let mut copy = data.to_vec();
        let at = random.below(len);
        let stretch = (1 + random.below(64)).min(len - at);
        match round % 3 {
            0 => {
                let value = random.next() as u8;
                copy[at..at + stretch].fill(value);
            }
            1 => {
                copy.drain(at..at + stretch);
            }
            _ => {
                let doubled = copy[at..at + stretch].to_vec();
                copy.splice(at..at, doubled);
            }
        }
        run(copy);
    }

    let elapsed = start.elapsed();
    println!("{name}: {made} damaged copies, {opened} still open, {elapsed:.1?}");
    // Nothing here takes long; a font that does is one that hangs.
    assert!(elapsed < Duration::from_secs(120 * scale as u64), "{name}: {elapsed:?}");
    (made, opened)
}

#[test]
fn damaged_embedded_fonts() {
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    let mut made = 0;
    let mut opened = 0;
    for (name, data) in common::embedded_fonts() {
        assert_eq!(exercise(data.into(), 0), 1, "{name}");
        // The Type 1 fonts are six times the size of the others.
        let rounds = if name.ends_with(".pfb") { 70 } else { 120 };
        let (m, o) = damage(name, data, 0, rounds, &mut random);
        made += m;
        opened += o;
    }
    println!("all: {made} damaged copies, {opened} still open");
    // Fonts are not that fragile: many of the copies are still fonts.
    assert!(opened > made / 10 && opened < made);
}

#[test]
fn damaged_synthetic_fonts() {
    let mut random = Random(0x0123_4567_89AB_CDEF);
    let mut made = 0;
    let mut opened = 0;
    for (name, data) in common::synthetic_fonts() {
        let faces = if name == "synthetic.ttc" { 2 } else { 1 };
        for face_index in 0..faces {
            assert_eq!(exercise(data.clone().into(), face_index), 1, "{name}");
            let rounds = if name == "synthetic.pfa" { 60 } else { 400 };
            let (m, o) = damage(name, &data, face_index, rounds, &mut random);
            made += m;
            opened += o;
        }
    }
    println!("all: {made} damaged copies, {opened} still open");
    assert!(opened > made / 10 && opened < made);
}

#[test]
fn damaged_system_fonts() {
    // The fonts of macOS that the comparison with FreeType reads, where
    // they are; those above 8 MB are left out, copying them takes too long.
    let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/ft-system/manifest.txt");
    let manifest = std::fs::read_to_string(manifest).expect("manifest.txt");
    let mut random = Random(0xDEAD_BEEF_CAFE_F00D);
    let mut fonts = 0;
    for line in manifest.lines().filter(|l| !l.starts_with('#') && !l.is_empty()) {
        let fields: Vec<&str> = line.split('\t').collect();
        let [key, index, _, _, path] = fields[..] else {
            panic!("manifest line: {line}");
        };
        let Ok(data) = std::fs::read(path) else {
            continue;
        };
        if data.len() > 8 << 20 {
            continue;
        }
        fonts += 1;
        let rounds = if data.len() > 1 << 20 { 12 } else { 40 };
        damage(key, &data, index.parse().expect("face index"), rounds, &mut random);
    }
    println!("{fonts} system fonts damaged");
}

/// Damages `rounds` copies of a font inside one of its tables only, so
/// that the font still opens and the damage is met while glyphs load.
fn damage_table(name: &str, data: &[u8], face_index: u32, tag: &[u8; 4], rounds: usize, random: &mut Random) -> usize {
    let Some(face) = Face::new(data.to_vec(), face_index, common::unicode_from_name) else {
        return 0;
    };
    // Where the table is in the file.
    let Some(table) = face.get_sfnt_table(u32::from_be_bytes(*tag)) else {
        return 0;
    };
    let start = table.as_ptr() as usize - face.get_data().as_ptr() as usize;
    let len = table.len();
    if len == 0 {
        return 0;
    }
    let started = Instant::now();
    let rounds = rounds * scale();
    let mut opened = 0;
    for round in 0..rounds {
        let mut copy = data.to_vec();
        // Most of a table of outlines is outlines: all over it, and at
        // its start, where it says what it holds.
        let window = if round % 4 == 0 { len.min(256) } else { len };
        for _ in 0..1 + random.below(if round % 2 == 0 { 3 } else { 400 }) {
            let at = start + random.below(window);
            copy[at] = match random.below(5) {
                0 => 0,
                1 => 0xFF,
                2 => copy[at] ^ (1 << random.below(8)),
                // The operators of charstrings.
                3 => random.below(32) as u8,
                _ => random.next() as u8,
            };
        }
        opened += exercise(copy.into(), face_index);
    }
    let elapsed = started.elapsed();
    let tag = String::from_utf8_lossy(tag);
    println!("{name} '{tag}': {rounds} damaged copies, {opened} still open, {elapsed:.1?}");
    assert!(elapsed < Duration::from_secs(120 * scale() as u64), "{name} '{tag}': {elapsed:?}");
    rounds
}

#[test]
fn damaged_outline_tables() {
    let mut random = Random(0x0123_4567_89AB_CDEF);
    let mut fonts: Vec<(String, Vec<u8>, u32)> = vec![
        ("synthetic.ttf".into(), common::synthetic_truetype(), 0),
        ("synthetic.otf".into(), common::synthetic_opentype(), 0),
    ];
    let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/ft-system/manifest.txt");
    let manifest = std::fs::read_to_string(manifest).expect("manifest.txt");
    for line in manifest.lines().filter(|l| !l.starts_with('#') && !l.is_empty()) {
        let fields: Vec<&str> = line.split('\t').collect();
        let [key, index, _, _, path] = fields[..] else {
            panic!("manifest line: {line}");
        };
        if let Ok(data) = std::fs::read(path)
            && data.len() <= 8 << 20
        {
            fonts.push((key.to_string(), data, index.parse().expect("face index")));
        }
    }
    let mut made = 0;
    for (name, data, index) in &fonts {
        let rounds = if data.len() > 1 << 20 { 24 } else { 80 };
        for tag in [b"glyf", b"loca", b"CFF ", b"CFF2", b"cmap", b"post", b"hmtx"] {
            made += damage_table(name, data, *index, tag, rounds, &mut random);
        }
    }
    println!("{} fonts, {made} copies damaged in a table", fonts.len());
}
