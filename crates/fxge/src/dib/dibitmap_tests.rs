// Copyright 2018 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxge/dib/cfx_dibitmap_unittest.cpp

//! The tests of `cfx_dibitmap_unittest.cpp`.
//!
//! Not ported, because what they test exists only in the Skia build:
//! `UnPreMultiplyFromPreMultiplied`, `UnPreMultiplyFromUnPreMultiplied`,
//! `PreMultiplyFromUnPreMultiplied`, `PreMultiplyFromPreMultiplied`.
//!
//! `MultiplyAlphaSimdMatchesScalar` and `MultiplyAlphaMaskSimdMatchesScalar`
//! call the Highway kernels of `cfx_dibitmap_hwy.cpp` on a row. The port has
//! the scalar loops inside `multiply_alpha` and `multiply_alpha_mask`, so
//! the two tests go through those, on a bitmap of one row; that leaves out
//! the row of no pixels, of which no bitmap can be made.

use fxcrt::Size;

use crate::dib::{BgraStruct, DIBitmap, DibFormat};

/// Boundary widths spanning the SSE4/AVX2/AVX-512 lane counts (4/8/16) plus
/// their one-off neighbours, the empty row, and a long run.
const SIMD_WIDTHS: [usize; 21] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 15, 16, 17, 31, 32, 33, 63, 64, 65, 100, 257,
];

#[track_caller]
fn expect_bgra_eq(expected: &BgraStruct<u8>, actual: &BgraStruct<u8>, width: usize, i: usize) {
    assert_eq!(expected.blue, actual.blue, "width {width} pixel {i}");
    assert_eq!(expected.green, actual.green, "width {width} pixel {i}");
    assert_eq!(expected.red, actual.red, "width {width} pixel {i}");
    assert_eq!(expected.alpha, actual.alpha, "width {width} pixel {i}");
}

fn make_bgra_row(width: usize) -> Vec<BgraStruct<u8>> {
    (0..width)
        .map(|i| BgraStruct {
            blue: (i * 7 + 1) as u8,
            green: (i * 13 + 2) as u8,
            red: (i * 29 + 3) as u8,
            alpha: i as u8, // cycles all 256 alphas
        })
        .collect()
}

/// 64 + 3: several vector iterations and a 3-pixel tail on every target.
const API_WIDTH: i32 = 67;
const API_HEIGHT: i32 = 2;

fn make_api_pixel(row: i32, i: i32) -> BgraStruct<u8> {
    BgraStruct {
        blue: (10 + i + row) as u8,
        green: (40 + i + row) as u8,
        red: (70 + i + row) as u8,
        alpha: (255 - 15 * i - 5 * row) as u8,
    }
}

/// Includes 0 and 255.
fn make_api_mask(row: i32, i: i32) -> u8 {
    (17 * i + 3 * row) as u8
}

/// `GetScanlineAs<FX_BGRA_STRUCT<uint8_t>>`
fn bgra_row(bitmap: &DIBitmap, line: i32) -> Vec<BgraStruct<u8>> {
    let (pixels, _) = bitmap.scanline(line).as_chunks::<4>();
    pixels
        .iter()
        .take(bitmap.width() as usize)
        .map(|p| BgraStruct {
            blue: p[0],
            green: p[1],
            red: p[2],
            alpha: p[3],
        })
        .collect()
}

/// Writes through `GetWritableScanlineAs<FX_BGRA_STRUCT<uint8_t>>`.
fn set_bgra_row(bitmap: &mut DIBitmap, line: i32, pixels: &[BgraStruct<u8>]) {
    let (dest, _) = bitmap.writable_scanline(line).as_chunks_mut::<4>();
    for (dest, pixel) in dest.iter_mut().zip(pixels) {
        *dest = [pixel.blue, pixel.green, pixel.red, pixel.alpha];
    }
}

#[test]
fn create() {
    let mut bitmap = DIBitmap::new();
    assert!(!bitmap.create(400, 300, DibFormat::Invalid));

    let mut bitmap = DIBitmap::new();
    assert!(bitmap.create(400, 300, DibFormat::Rgb1bpp));
}

#[test]
fn calculate_pitch_and_size_good() {
    // Simple case with no provided pitch.
    let result = DIBitmap::calculate_pitch_and_size(100, 200, DibFormat::Bgra, 0).expect("some");
    assert_eq!(400, result.pitch);
    assert_eq!(80000, result.size);

    // Simple case with no provided pitch and different format.
    let result = DIBitmap::calculate_pitch_and_size(100, 200, DibFormat::Rgb8bpp, 0).expect("some");
    assert_eq!(100, result.pitch);
    assert_eq!(20000, result.size);

    // Simple case with provided pitch matching width * bpp.
    let result = DIBitmap::calculate_pitch_and_size(100, 200, DibFormat::Bgra, 400).expect("some");
    assert_eq!(400, result.pitch);
    assert_eq!(80000, result.size);

    // Simple case with provided pitch, where pitch exceeds width * bpp.
    let result = DIBitmap::calculate_pitch_and_size(100, 200, DibFormat::Bgra, 455).expect("some");
    assert_eq!(455, result.pitch);
    assert_eq!(91000, result.size);
}

#[test]
fn calculate_pitch_and_size_bad() {
    // Bad width / height.
    let bad_dimensions = [
        Size::new(0, 0),
        Size::new(-1, -1),
        Size::new(-1, 0),
        Size::new(0, -1),
        Size::new(0, 200),
        Size::new(100, 0),
        Size::new(-1, 200),
        Size::new(100, -1),
    ];
    for dimension in &bad_dimensions {
        assert!(
            DIBitmap::calculate_pitch_and_size(
                dimension.width,
                dimension.height,
                DibFormat::Bgra,
                0
            )
            .is_none()
        );
        assert!(
            DIBitmap::calculate_pitch_and_size(
                dimension.width,
                dimension.height,
                DibFormat::Bgra,
                1
            )
            .is_none()
        );
    }

    // Bad format.
    assert!(DIBitmap::calculate_pitch_and_size(100, 200, DibFormat::Invalid, 0).is_none());
    assert!(DIBitmap::calculate_pitch_and_size(100, 200, DibFormat::Invalid, 800).is_none());

    // Width too wide for claimed pitch.
    assert!(DIBitmap::calculate_pitch_and_size(101, 200, DibFormat::Bgra, 400).is_none());

    // Overflow cases with calculated pitch.
    assert!(DIBitmap::calculate_pitch_and_size(1073747000, 1, DibFormat::Bgra, 0).is_none());
    assert!(DIBitmap::calculate_pitch_and_size(1048576, 1024, DibFormat::Bgra, 0).is_none());
    assert!(DIBitmap::calculate_pitch_and_size(4194304, 1024, DibFormat::Rgb8bpp, 0).is_none());

    // Overflow cases with provided pitch. (The original passes 2147484000u
    // as the `int` width, where it is negative.)
    assert!(
        DIBitmap::calculate_pitch_and_size(2147484000u32 as i32, 1, DibFormat::Bgra, 2147484000)
            .is_none()
    );
    assert!(DIBitmap::calculate_pitch_and_size(1048576, 1024, DibFormat::Bgra, 4194304).is_none());
    assert!(
        DIBitmap::calculate_pitch_and_size(4194304, 1024, DibFormat::Rgb8bpp, 4194304).is_none()
    );
}

// FAILS until `crate::calculate_pitch` is fixed (the bug is there, not in
// dibitmap.rs): `calculate_pitch32` and `calculate_pitch8` round up with
// `pitch.checked_add(31)? / 32` and `pitch.checked_add(7)? / 8`, which
// overflow for a pitch in bits within 31 (or 7) of 2^32, where the original's
// `fxcrt::CeilDiv` "never overflows, unlike (dividend + divisor - 1) /
// divisor". The first case below is such a pitch: 8 * 536870911 bits. The
// fix: `pitch.div_ceil(32).checked_mul(4)` and `Some(pitch.div_ceil(8))`.
#[test]
fn calculate_pitch_and_size_boundary() {
    // Test boundary condition for pitch overflow.
    let result =
        DIBitmap::calculate_pitch_and_size(536870911, 4, DibFormat::Rgb8bpp, 0).expect("some");
    assert_eq!(536870912, result.pitch);
    assert_eq!(2147483648, result.size);
    assert!(DIBitmap::calculate_pitch_and_size(536870912, 4, DibFormat::Rgb8bpp, 0).is_none());

    // Test boundary condition for size overflow.
    let result =
        DIBitmap::calculate_pitch_and_size(68174084, 63, DibFormat::Rgb8bpp, 0).expect("some");
    assert_eq!(68174084, result.pitch);
    assert_eq!(4294967292, result.size);
    assert!(DIBitmap::calculate_pitch_and_size(68174085, 63, DibFormat::Rgb8bpp, 0).is_none());
}

#[test]
fn get_scanline_as_with_24bpp() {
    let mut bitmap = DIBitmap::new();
    assert!(bitmap.create(3, 3, DibFormat::Bgr));
    assert_eq!(3, bitmap.width());
    assert_eq!(12, bitmap.pitch());
    assert_eq!(36, bitmap.buffer().len());
    assert_eq!(12, bitmap.scanline(0).len());
    // GetScanlineAs<FX_BGR_STRUCT<uint8_t>>(0).size(): the pixels of the
    // scanline, without the unused space at its end.
    let width = bitmap.width() as usize;
    assert_eq!(
        3,
        bitmap
            .scanline(0)
            .as_chunks::<3>()
            .0
            .iter()
            .take(width)
            .count()
    );
    assert_eq!(36, bitmap.writable_buffer().len());
    assert_eq!(12, bitmap.writable_scanline(0).len());
    assert_eq!(
        3,
        bitmap
            .writable_scanline(0)
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
            .take(width)
            .count()
    );
}

#[test]
fn convert_format_bgr_to_bgra() {
    let mut bitmap = DIBitmap::new();
    assert!(bitmap.create(2, 1, DibFormat::Bgr));
    // Blue, green, red.
    bitmap.writable_scanline(0)[..6].copy_from_slice(&[11, 22, 33, 44, 55, 66]);

    assert!(bitmap.convert_format(DibFormat::Bgra));
    assert_eq!(2, bitmap.width());
    assert_eq!(1, bitmap.height());
    assert_eq!(DibFormat::Bgra, bitmap.format());
    let bgra_row = bgra_row(&bitmap, 0);
    assert_eq!(11, bgra_row[0].blue);
    assert_eq!(22, bgra_row[0].green);
    assert_eq!(33, bgra_row[0].red);
    assert_eq!(255, bgra_row[0].alpha);
    assert_eq!(44, bgra_row[1].blue);
    assert_eq!(55, bgra_row[1].green);
    assert_eq!(66, bgra_row[1].red);
    assert_eq!(255, bgra_row[1].alpha);
}

#[test]
fn multiply_alpha_mask_from_bgrx() {
    let mut bitmap = DIBitmap::new();
    assert!(bitmap.create(2, 1, DibFormat::Bgrx));
    set_bgra_row(
        &mut bitmap,
        0,
        &[
            BgraStruct {
                blue: 10,
                green: 20,
                red: 30,
                alpha: 0,
            },
            BgraStruct {
                blue: 40,
                green: 50,
                red: 60,
                alpha: 0,
            },
        ],
    );

    let mut mask = DIBitmap::new();
    assert!(mask.create(2, 1, DibFormat::Mask8bpp));
    let mask_row = mask.writable_scanline(0);
    mask_row[0] = 0x12;
    mask_row[1] = 0x34;

    assert!(bitmap.multiply_alpha_mask(&mask));
    assert_eq!(2, bitmap.width());
    assert_eq!(1, bitmap.height());
    assert_eq!(DibFormat::Bgra, bitmap.format());
    let out_row = bgra_row(&bitmap, 0);
    assert_eq!(10, out_row[0].blue);
    assert_eq!(20, out_row[0].green);
    assert_eq!(30, out_row[0].red);
    assert_eq!(0x12, out_row[0].alpha);
    assert_eq!(40, out_row[1].blue);
    assert_eq!(50, out_row[1].green);
    assert_eq!(60, out_row[1].red);
    assert_eq!(0x34, out_row[1].alpha);
}

/// Vector body + sub-vector tail: SIMD matches the scalar alpha * f / 255
/// across lane-count boundaries and every constant alpha factor.
///
/// Through `multiply_alpha`, which makes its factor as
/// `uint8_t(alpha * 255.0f)`: `(factor + 0.5) / 255` gives every factor up
/// to 254, and 1.0 the factor 255 (for which it changes nothing, as
/// `alpha * 255 / 255` does not).
#[test]
fn multiply_alpha_simd_matches_scalar() {
    for width in SIMD_WIDTHS {
        if width == 0 {
            // No bitmap has a row without pixels.
            continue;
        }
        let src = make_bgra_row(width);
        for factor in 0..=255u32 {
            let mut work = DIBitmap::new();
            assert!(work.create(width as i32, 1, DibFormat::Bgra));
            set_bgra_row(&mut work, 0, &src);
            let alpha = if factor == 255 {
                1.0
            } else {
                (factor as f32 + 0.5) / 255.0
            };
            assert_eq!(factor, u32::from((alpha * 255.0) as u8));
            assert!(work.multiply_alpha(alpha));
            let work = bgra_row(&work, 0);
            assert_eq!(width, work.len());
            for i in 0..width {
                let mut expected = src[i];
                expected.alpha = (u32::from(src[i].alpha) * factor / 255) as u8;
                expect_bgra_eq(&expected, &work[i], width, i);
            }
        }
    }
}

/// Same, for the per-pixel mask variant alpha * mask / 255. Mask bytes vary
/// across pixels, and the shift sweeps every mask value over each alpha.
#[test]
fn multiply_alpha_mask_simd_matches_scalar() {
    for width in SIMD_WIDTHS {
        if width == 0 {
            // No bitmap has a row without pixels.
            continue;
        }
        let src = make_bgra_row(width);
        let mut mask = DIBitmap::new();
        assert!(mask.create(width as i32, 1, DibFormat::Mask8bpp));
        for shift in 0..256usize {
            for (i, m) in mask.writable_scanline(0).iter_mut().take(width).enumerate() {
                *m = (i * 37 + 11 + shift) as u8;
            }
            let mut work = DIBitmap::new();
            assert!(work.create(width as i32, 1, DibFormat::Bgra));
            set_bgra_row(&mut work, 0, &src);
            assert!(work.multiply_alpha_mask(&mask));
            let work = bgra_row(&work, 0);
            assert_eq!(width, work.len());
            for i in 0..width {
                let mut expected = src[i];
                expected.alpha =
                    (u32::from(src[i].alpha) * u32::from(mask.scanline(0)[i]) / 255) as u8;
                expect_bgra_eq(&expected, &work[i], width, i);
            }
        }
    }
}

/// Public API, multi-row kBgra: row loop, float -> uint8_t factor, BGR kept.
#[test]
fn multiply_alpha_on_bgra() {
    let mut bitmap = DIBitmap::new();
    assert!(bitmap.create(API_WIDTH, API_HEIGHT, DibFormat::Bgra));
    for row in 0..API_HEIGHT {
        let pixels: Vec<_> = (0..API_WIDTH).map(|i| make_api_pixel(row, i)).collect();
        set_bgra_row(&mut bitmap, row, &pixels);
    }

    const BITMAP_ALPHA: u32 = 127; // uint8_t(0.5f * 255.0f)
    assert!(bitmap.multiply_alpha(0.5));
    assert_eq!(DibFormat::Bgra, bitmap.format());
    for row in 0..API_HEIGHT {
        let out_row = bgra_row(&bitmap, row);
        for i in 0..API_WIDTH {
            let mut expected = make_api_pixel(row, i);
            expected.alpha = (u32::from(expected.alpha) * BITMAP_ALPHA / 255) as u8;
            expect_bgra_eq(
                &expected,
                &out_row[i as usize],
                API_WIDTH as usize,
                i as usize,
            );
        }
    }
}

/// Public API, multi-row kBgra: alpha * mask, unlike kBgrx (alpha = mask).
#[test]
fn multiply_alpha_mask_on_bgra() {
    let mut bitmap = DIBitmap::new();
    assert!(bitmap.create(API_WIDTH, API_HEIGHT, DibFormat::Bgra));
    let mut mask = DIBitmap::new();
    assert!(mask.create(API_WIDTH, API_HEIGHT, DibFormat::Mask8bpp));
    for row in 0..API_HEIGHT {
        let pixels: Vec<_> = (0..API_WIDTH).map(|i| make_api_pixel(row, i)).collect();
        set_bgra_row(&mut bitmap, row, &pixels);
        let mask_row = mask.writable_scanline(row);
        for i in 0..API_WIDTH {
            mask_row[i as usize] = make_api_mask(row, i);
        }
    }

    assert!(bitmap.multiply_alpha_mask(&mask));
    assert_eq!(DibFormat::Bgra, bitmap.format());
    for row in 0..API_HEIGHT {
        let out_row = bgra_row(&bitmap, row);
        for i in 0..API_WIDTH {
            let mut expected = make_api_pixel(row, i);
            expected.alpha =
                (u32::from(expected.alpha) * u32::from(make_api_mask(row, i)) / 255) as u8;
            expect_bgra_eq(
                &expected,
                &out_row[i as usize],
                API_WIDTH as usize,
                i as usize,
            );
        }
    }
}
