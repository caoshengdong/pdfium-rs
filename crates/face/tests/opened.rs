// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Which damaged fonts open. PDFium takes a substitute for a font FreeType
//! refuses; if `Face::new` opened it, its text would be drawn with empty
//! glyphs. The reference (tests/data/opened.txt) says for many damaged
//! copies of each font whether FreeType opens them, and has a checksum of
//! their glyphs; `make_reference.sh` makes it with `opened.c`, which damages
//! the fonts as this file does.

mod common;

use common::Random;
use face::Face;

struct Checksum(u32);

impl Checksum {
    fn add(&mut self, value: i64) {
        self.0 = common::fnv_step(self.0, &(value as u32).to_le_bytes());
    }
}

/// The cipher of the encrypted part of a Type 1 font.
fn cipher(bytes: &mut [u8], decrypt: bool) {
    let mut r = 55665u16;
    for b in bytes {
        let input = *b;
        *b = input ^ (r >> 8) as u8;
        let ciphertext = if decrypt { input } else { *b };
        r = u16::from(ciphertext).wrapping_add(r).wrapping_mul(52845).wrapping_add(22719);
    }
}

fn damage(font: &[u8], random: &mut Random) -> Vec<u8> {
    let is_sfnt = font[0] == 0 || font[0] == b'O';
    let is_pfb = font[0] == 0x80;
    let mut copy = font.to_vec();
    let kind = random.below(4);
    if kind == 0 {
        copy.truncate(random.below(font.len()));
    } else if kind == 1 && is_sfnt {
        // Tables that are not there: another tag.
        for _ in 0..1 + random.below(3) {
            copy[12 + 16 * random.below(usize::from(font[5]))] = b'-';
        }
    } else {
        // The encrypted segment of a PFB file.
        let size_at = |at: usize| usize::from(font[at]) | usize::from(font[at + 1]) << 8 | usize::from(font[at + 2]) << 16;
        let secret = (is_pfb && kind == 2).then(|| {
            let start = 6 + size_at(2);
            start + 6..start + 6 + size_at(start + 2)
        });
        if let Some(secret) = &secret {
            cipher(&mut copy[secret.clone()], true);
        }
        let first = secret.as_ref().map_or(0, |s| s.start);
        let window = [20, 300, 3000, secret.as_ref().map_or(font.len(), |s| s.len())][random.below(4)];
        for _ in 0..1 + random.below(2) {
            let at = first + random.below(window.min(font.len() - first));
            let value = random.below(20);
            copy[at] = match b"\x00\x01\x80\xFF /[(<0".get(value) {
                Some(&likely) => likely,
                None => random.below(256) as u8,
            };
        }
        if let Some(secret) = secret {
            cipher(&mut copy[secret], false);
        }
    }
    copy
}

/// The line of the reference: the bits and the checksum.
fn open_copies(font: &[u8], copies: usize) -> String {
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    let mut checksum = Checksum(2_166_136_261);
    let mut line = String::new();
    let mut digit = 0;
    for n in 0..copies {
        let face = Face::new(damage(font, &mut random), 0, common::unicode_from_name);
        digit = digit << 1 | u32::from(face.is_some());
        if n % 4 == 3 {
            line.push(char::from_digit(digit, 16).unwrap());
            digit = 0;
        }
        let Some(face) = face else {
            continue;
        };
        checksum.add(i64::from(face.get_glyph_count()));
        checksum.add(i64::from(face.is_scalable()));
        checksum.add(face.get_char_map_count() as i64);
        checksum.add(i64::from(face.get_units_per_em()));
        checksum.add(i64::from(face.get_ascender()));
        checksum.add(i64::from(face.get_descender()));
        for g in 0..face.get_glyph_count().min(20) {
            let Some(glyph) = face.load_glyph(g as u32) else {
                checksum.add(-1);
                continue;
            };
            checksum.add(glyph.metrics.hori_advance);
            checksum.add(glyph.outline.points.len() as i64);
            for point in &glyph.outline.points {
                checksum.add(point.x);
                checksum.add(point.y);
            }
        }
    }
    format!("{line}\t{:08x}", checksum.0)
}

#[test]
fn damaged_fonts_open_as_with_freetype() {
    let mut fonts: Vec<(String, Vec<u8>)> = Vec::new();
    for (name, data) in common::synthetic_fonts().into_iter().chain(common::hinting_fonts()) {
        fonts.push((name.to_string(), data));
    }
    for (name, data) in common::embedded_fonts() {
        fonts.push((name.to_string(), data.to_vec()));
    }
    let resources = concat!(env!("CARGO_MANIFEST_DIR"), "/../fxge/tests/resources/fonts/");
    let mut checked = 0;
    for line in include_str!("data/opened.txt").lines().filter(|l| !l.starts_with('#')) {
        let mut fields = line.splitn(3, '\t');
        let (Some(name), Some(copies), Some(expected)) = (fields.next(), fields.next(), fields.next()) else {
            panic!("{line}");
        };
        let data = match fonts.iter().find(|(n, _)| n == name) {
            Some((_, data)) => data.clone(),
            None => std::fs::read(format!("{resources}{name}")).unwrap(),
        };
        let copies = copies.parse().unwrap();
        assert_eq!(open_copies(&data, copies), expected, "{name}");
        checked += copies;
    }
    assert!(checked >= 5000, "{checked}");
}

/// Changes the tags of tables, so that they are not there.
fn without(font: &[u8], tags: &[&[u8; 4]]) -> Vec<u8> {
    let mut font = font.to_vec();
    let count = usize::from(font[5]);
    for entry in font[12..].as_chunks_mut::<16>().0.iter_mut().take(count) {
        if tags.iter().any(|t| entry.starts_with(&t[..])) {
            entry[0] = b'-';
        }
    }
    font
}

fn opens(font: Vec<u8>) -> bool {
    Face::new(font, 0, common::unicode_from_name).is_some()
}

/// The four ways of damage found in PDFium's test files.
#[test]
fn fonts_that_get_a_substitute() {
    let font = common::synthetic_truetype();
    assert!(opens(font.clone()));
    // An empty font has a `loca` table at least.
    assert!(opens(without(&font, &[b"glyf"])));
    assert!(!opens(without(&font, &[b"loca"])));
    // bug_182, vertical_text: cut short before `glyf` and `loca`.
    assert!(!opens(without(&font, &[b"glyf", b"loca"])));
    assert!(!opens(without(&font, &[b"glyf", b"loca", b"cmap", b"name", b"post"])));
    // marked_content_id: an Apple font, which needs no `hhea`.
    let mut apple = font.clone();
    apple[..4].copy_from_slice(b"true");
    assert!(opens(without(&apple, &[b"hhea"])));
    assert!(!opens(without(&apple, &[b"hhea", b"hmtx", b"glyf", b"loca"])));
    // bug_444176962: garbage in `head`. The units per em are from 16 to
    // 16384.
    let entry = font[12..].chunks(16).find(|e| e.starts_with(b"head")).unwrap();
    let head = u32::from_be_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
    for (units, valid) in [(0u16, false), (15, false), (16, true), (16384, true), (16385, false), (24335, false)] {
        let mut font = font.clone();
        font[head + 18..head + 20].copy_from_slice(&units.to_be_bytes());
        assert_eq!(opens(font), valid, "{units}");
    }
}
