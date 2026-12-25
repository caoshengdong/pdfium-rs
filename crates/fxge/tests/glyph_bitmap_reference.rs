// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Compares the glyph bitmaps with those of FreeType: all glyphs of the 16
//! fonts PDFium embeds and of a TrueType font, in the sizes and slants of
//! data/glyph_bitmaps_configs.txt, for every anti-aliasing mode.
//!
//! data/glyph_bitmaps.txt has a checksum of FreeType's bitmaps for each
//! font, size and mode. To see what is different, run
//! data/make_glyph_bitmaps.sh, which keeps the bitmaps in a folder, and set
//! `GLYPH_BITMAPS` to that folder. If `GLYPH_BITMAPS_WRITE` has a file name
//! too, the checksums of FreeType's bitmaps are written there.

use std::fmt::Write as _;
use std::path::PathBuf;

use face::{Face, FixedMatrix};
use fxge::font_raster::{RasterizedGlyph, is_matrix_applied, render_outline};
use fxge::font_util::FontAntiAliasingMode;

const FONT_COUNT: usize = 17;

/// Font and size where the monochrome bitmaps are not all the same: two
/// glyphs of the first and one of the second, each by one pixel or two.
const KNOWN_MONO_DIFFERENCES: [(usize, usize); 2] = [(0, 0), (12, 0)];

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

fn font_data(index: usize) -> &'static [u8] {
    match index {
        14 => fontdata::generic_serif_font_data(),
        15 => fontdata::generic_sans_font_data(),
        16 => include_bytes!("resources/fonts/roboto.ttf"),
        _ => fontdata::standard_font_data(index).unwrap(),
    }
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
    let face = Face::new(font_data(index), 0, |name| {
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
            let mut hash = 0xcbf2_9ce4_8422_2325;
            let mut expected_hash = hash;
            let (mut different, mut max_difference, mut other_size) = (0, 0, 0);
            for gid in 0..face.get_glyph_count() as u32 {
                let glyph = face
                    .load_glyph_scaled(
                        gid,
                        64,
                        64,
                        Some(matrix).filter(|matrix| is_matrix_applied(matrix)),
                    )
                    .and_then(|glyph| {
                        let mut outline = glyph.outline;
                        if *level > 0 {
                            let _ = outline.embolden(*level);
                        }
                        render_outline(outline, mode)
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
    let expected: Vec<&str> = expected.lines().filter(|l| !l.starts_with('#')).collect();
    let actual: Vec<&str> = actual.lines().collect();
    assert_eq!(expected.len(), actual.len());
    let different: Vec<String> = std::iter::zip(&expected, &actual)
        .filter(|(expected, actual)| expected != actual)
        .map(|(expected, _)| expected.rsplit_once(' ').unwrap().0.to_owned())
        .collect();
    let known = KNOWN_MONO_DIFFERENCES.map(|(font, config)| format!("{font} {config} mono"));
    assert_eq!(different, known);
}
