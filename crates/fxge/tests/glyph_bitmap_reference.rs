// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Compares the glyph bitmaps with those of FreeType: all glyphs of the 16
//! fonts PDFium embeds and of three TrueType fonts, in the sizes and slants
//! of data/glyph_bitmaps_configs.txt, for every anti-aliasing mode. The last
//! two fonts are drawn with their instructions, as `Face::render_glyph` does
//! it. The very last is Arial of macOS, which is left out where it is missing
//! or of another version.
//!
//! data/glyph_bitmaps.txt has a checksum of FreeType's bitmaps for each
//! font, size and mode. To see what is different, run
//! data/make_glyph_bitmaps.sh, which keeps the bitmaps in a folder, and set
//! `GLYPH_BITMAPS` to that folder. If `GLYPH_BITMAPS_WRITE` has a file name
//! too, the checksums of FreeType's bitmaps are written there.

use std::borrow::Cow;
use std::fmt::Write as _;
use std::path::PathBuf;

use face::{Face, FixedMatrix};
use fxge::font_raster::{RasterizedGlyph, is_matrix_applied, render_glyph};
use fxge::font_util::FontAntiAliasingMode;

const FONT_COUNT: usize = 19;

/// The fonts from this one on are hinted.
const FIRST_HINTED_FONT: usize = 17;

const SYSTEM_FONT: usize = 18;
const SYSTEM_FONT_PATH: &str = "/System/Library/Fonts/Supplemental/Arial.ttf";
const SYSTEM_FONT_CHECKSUM: u64 = 0x2a7b_70f9_cc41_bb6b;

/// Font and size where the monochrome bitmaps are not all the same: two
/// glyphs of the first, one of the second and 14 of 3381 of the third, each
/// by one pixel or two.
const KNOWN_MONO_DIFFERENCES: [(usize, usize); 3] = [(0, 0), (12, 0), (18, 7)];

const MODES: [(&str, FontAntiAliasingMode); 3] = [
    ("gray", FontAntiAliasingMode::Normal),
    ("mono", FontAntiAliasingMode::Mono),
    ("lcd", FontAntiAliasingMode::Lcd),
];

fn data_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name)
}

/// `None` for a font that is not here.
fn font_data(index: usize) -> Option<Cow<'static, [u8]>> {
    if index == SYSTEM_FONT {
        let data = std::fs::read(SYSTEM_FONT_PATH).ok()?;
        let is_same = checksum(CHECKSUM_START, &data) == SYSTEM_FONT_CHECKSUM;
        return is_same.then_some(data.into());
    }
    let data: &'static [u8] = match index {
        14 => fontdata::generic_serif_font_data(),
        15 => fontdata::generic_sans_font_data(),
        16 => include_bytes!("resources/fonts/roboto.ttf"),
        17 => include_bytes!("resources/fonts/bug_377948405.ttf"),
        _ => fontdata::standard_font_data(index).unwrap(),
    };
    Some(data.into())
}

fn configs() -> Vec<(FixedMatrix, i64)> {
    let text = std::fs::read_to_string(data_path("glyph_bitmaps_configs.txt")).unwrap();
    text.lines()
        .map(|line| {
            let numbers: Vec<i64> = line.split(' ').map(|n| n.parse().unwrap()).collect();
            let [xx, xy, yx, yy, level] = numbers[..] else {
                panic!("{line}");
            };
            (FixedMatrix { xx, xy, yx, yy }, level)
        })
        .collect()
}

/// The bitmap as glyph_bitmaps.c writes it.
fn record(glyph: Option<&RasterizedGlyph>, is_mono: bool) -> Vec<u8> {
    let Some(glyph) = glyph else {
        return vec![0; 16];
    };
    let header = [glyph.left, glyph.top, glyph.width, glyph.rows];
    let mut record: Vec<u8> = header.iter().flat_map(|n| n.to_le_bytes()).collect();
    let bytes = if is_mono {
        (glyph.width as usize).div_ceil(8)
    } else {
        glyph.width as usize
    };
    for row in glyph.buffer.chunks_exact(glyph.pitch as usize) {
        record.extend(&row[..bytes]);
    }
    record
}

const CHECKSUM_START: u64 = 0xcbf2_9ce4_8422_2325;

/// FNV-1a
fn checksum(hash: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(hash, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
    })
}

/// FreeType's record at the start of `data`.
fn take_record<'a>(data: &mut &'a [u8], is_mono: bool) -> &'a [u8] {
    let number = |i: usize| u32::from_le_bytes(data[i * 4..i * 4 + 4].try_into().unwrap()) as usize;
    let (width, rows) = (number(2), number(3));
    let bytes = if is_mono { width.div_ceil(8) } else { width };
    let (record, rest) = data.split_at(16 + bytes * rows);
    *data = rest;
    record
}

fn render_font(index: usize) -> String {
    let mut lines = String::new();
    let Some(data) = font_data(index) else {
        println!("font {index} is not here");
        return lines;
    };
    let face = Face::new(data.into_owned(), 0, |name| {
        fontdata::fxft_unicode_from_adobe_name(name)
    })
    .unwrap();
    let bitmaps = std::env::var_os("GLYPH_BITMAPS")
        .map(|folder| std::fs::read(PathBuf::from(folder).join(index.to_string())).unwrap());
    let mut expected = bitmaps.as_deref();
    let writes_expected = expected.is_some() && std::env::var_os("GLYPH_BITMAPS_WRITE").is_some();
    for (config, (matrix, level)) in configs().iter().enumerate() {
        for (name, mode) in MODES {
            let is_mono = mode == FontAntiAliasingMode::Mono;
            let mut hash = CHECKSUM_START;
            let mut expected_hash = hash;
            let (mut different, mut max_difference, mut other_size) = (0, 0, 0);
            for gid in 0..face.get_glyph_count() as u32 {
                let matrix = Some(matrix).filter(|matrix| is_matrix_applied(matrix));
                let hinted = if index >= FIRST_HINTED_FONT {
                    face.load_glyph_hinted(gid, 64, 64, matrix, true)
                } else {
                    None
                };
                let glyph = hinted
                    .or_else(|| face.load_glyph_scaled(gid, 64, 64, matrix))
                    .and_then(|mut glyph| {
                        if *level > 0 {
                            let _ = glyph.outline.embolden(*level);
                        }
                        render_glyph(glyph, mode)
                    });
                let actual = record(glyph.as_ref(), is_mono);
                hash = checksum(hash, &actual);
                if let Some(expected) = &mut expected {
                    let expected = take_record(expected, is_mono);
                    expected_hash = checksum(expected_hash, expected);
                    if expected == actual {
                        continue;
                    }
                    different += 1;
                    if expected[..16] != actual[..16] {
                        other_size += 1;
                    } else {
                        let difference = |(a, b): (&u8, &u8)| a.abs_diff(*b);
                        let bytes = expected.iter().zip(&actual).skip(16);
                        max_difference = max_difference.max(bytes.map(difference).max().unwrap());
                    }
                }
            }
            if different > 0 {
                eprintln!(
                    "font {index} config {config} {name}: {different} of {} different, \
                     {other_size} of another size, at most by {max_difference}",
                    face.get_glyph_count()
                );
            }
            if writes_expected {
                hash = expected_hash;
            }
            writeln!(lines, "{index} {config} {name} {hash:016x}").unwrap();
        }
    }
    lines
}

#[test]
fn glyph_bitmaps_are_those_of_freetype() {
    let actual: Vec<String> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..FONT_COUNT)
            .map(|index| scope.spawn(move || render_font(index)))
            .collect();
        threads.into_iter().map(|t| t.join().unwrap()).collect()
    });
    let actual = actual.concat();
    if let Some(path) = std::env::var_os("GLYPH_BITMAPS_WRITE") {
        assert!(std::env::var_os("GLYPH_BITMAPS").is_some());
        let header = "# Font, size, mode, FNV-1a of the bitmaps FreeType 2.15.0 makes.\n";
        std::fs::write(path, format!("{header}{actual}")).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(data_path("glyph_bitmaps.txt")).unwrap();
    let is_here = |line: &str| {
        font_data(SYSTEM_FONT).is_some() || !line.starts_with(&format!("{SYSTEM_FONT} "))
    };
    let expected: Vec<&str> = expected
        .lines()
        .filter(|line| !line.starts_with('#') && is_here(line))
        .collect();
    let actual: Vec<&str> = actual.lines().collect();
    assert_eq!(expected.len(), actual.len());
    let different: Vec<String> = std::iter::zip(&expected, &actual)
        .filter(|(expected, actual)| expected != actual)
        .map(|(expected, _)| expected.rsplit_once(' ').unwrap().0.to_owned())
        .collect();
    let known: Vec<String> = KNOWN_MONO_DIFFERENCES
        .iter()
        .map(|(font, config)| format!("{font} {config} mono"))
        .filter(|line| is_here(line))
        .collect();
    assert_eq!(different, known);
}
