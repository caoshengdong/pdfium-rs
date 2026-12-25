// Copyright 2020 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxge/dib/cfx_dibbase_unittest.cpp

//! The tests of `cfx_dibbase_unittest.cpp` that need the stretch engine and
//! the image transformer: `StretchTo*`, `TransformTo*` and
//! `CFXImageTransformerTest.OverflowingDimensions`.
//!
//! To run them, add to the end of `dibbase.rs`:
//!
//! ```text
//! #[cfg(test)]
//! #[path = "dibbase_stretch_tests.rs"]
//! mod stretch_tests;
//! ```

use fxcrt::{Matrix, Rect};

use crate::dib::{DIBBase, DIBitmap, DibFormat, ImageTransformer, ResampleOptions};

/// The pixels of a 32-bit scanline as the `uint32_t` the original reads
/// them as (`GetScanlineAs<uint32_t>`).
fn pixels_u32(bitmap: &DIBitmap, line: i32) -> Vec<u32> {
    let (pixels, _) = bitmap.scanline(line).as_chunks::<4>();
    pixels
        .iter()
        .take(bitmap.width() as usize)
        .map(|p| u32::from_le_bytes(*p))
        .collect()
}

fn set_pixels_u32(bitmap: &mut DIBitmap, line: i32, pixels: &[u32]) {
    let (dest, _) = bitmap.writable_scanline(line).as_chunks_mut::<4>();
    for (dest, pixel) in dest.iter_mut().zip(pixels) {
        *dest = pixel.to_le_bytes();
    }
}

#[test]
fn stretch_to_empty() {
    let mut bitmap = DIBitmap::new();
    assert!(bitmap.create(2, 3, DibFormat::Bgra));
    let dib: &dyn DIBBase = &bitmap;

    assert!(
        dib.stretch_to(0, 3, &ResampleOptions::new(), None)
            .is_none()
    );
    assert!(
        dib.stretch_to(2, 0, &ResampleOptions::new(), None)
            .is_none()
    );

    const OUT_OF_BOUNDS_CLIP: Rect = Rect::new(10, 10, 20, 20);
    assert!(
        dib.stretch_to(4, 6, &ResampleOptions::new(), Some(&OUT_OF_BOUNDS_CLIP))
            .is_none()
    );
}

#[test]
fn stretch_to_mask_flip_and_clip() {
    let mut bitmap = DIBitmap::new();
    assert!(bitmap.create(2, 2, DibFormat::Mask8bpp));
    bitmap.writable_scanline(0)[..2].copy_from_slice(&[0x10, 0x20]);
    bitmap.writable_scanline(1)[..2].copy_from_slice(&[0x30, 0x40]);
    let dib: &dyn DIBBase = &bitmap;

    const CLIP: Rect = Rect::new(1, 0, 3, 2);
    let result = dib
        .stretch_to(-4, 2, &ResampleOptions::new(), Some(&CLIP))
        .expect("stretched");
    assert_eq!(2, result.width());
    assert_eq!(2, result.height());
    assert_eq!(DibFormat::Mask8bpp, result.format());
    assert_eq!(&[0x1c, 0x14], &result.scanline(0)[..2]);
    assert_eq!(&[0x3c, 0x34], &result.scanline(1)[..2]);
}

#[test]
fn stretch_to_grayscale() {
    let mut bitmap = DIBitmap::new();
    assert!(bitmap.create(2, 2, DibFormat::Rgb8bpp));
    bitmap.writable_scanline(0)[..2].copy_from_slice(&[0x10, 0x20]);
    bitmap.writable_scanline(1)[..2].copy_from_slice(&[0x30, 0x40]);
    let dib: &dyn DIBBase = &bitmap;

    let result = dib
        .stretch_to(4, -2, &ResampleOptions::new(), None)
        .expect("stretched");
    assert_eq!(4, result.width());
    assert_eq!(2, result.height());
    assert_eq!(DibFormat::Rgb8bpp, result.format());
    assert!(!result.has_palette());
    assert_eq!(&[0x30, 0x34, 0x3c, 0x40], &result.scanline(0)[..4]);
    assert_eq!(&[0x10, 0x14, 0x1c, 0x20], &result.scanline(1)[..4]);
}

#[test]
fn stretch_to_bgra() {
    let mut bitmap = DIBitmap::new();
    assert!(bitmap.create(2, 1, DibFormat::Bgra));
    set_pixels_u32(&mut bitmap, 0, &[0xff112233, 0xff445566]);
    let dib: &dyn DIBBase = &bitmap;

    let result = dib
        .stretch_to(4, 2, &ResampleOptions::new(), None)
        .expect("stretched");
    assert_eq!(4, result.width());
    assert_eq!(2, result.height());
    assert_eq!(DibFormat::Bgra, result.format());
    assert_eq!(
        vec![0xff112233, 0xff112233, 0xff445566, 0xff445566],
        pixels_u32(&result, 0)
    );
    assert_eq!(
        vec![0xff112233, 0xff112233, 0xff445566, 0xff445566],
        pixels_u32(&result, 1)
    );
}

#[test]
fn transform_to_empty() {
    let mut bitmap = DIBitmap::new();
    assert!(bitmap.create(2, 3, DibFormat::Bgra));
    let dib: &dyn DIBBase = &bitmap;

    // The original starts `left` and `top` at -1 to see them set to 0.
    let (result, left, top) = dib.transform_to(&Matrix::new(0.0, 0.0, 0.0, 0.0, 10.0, 20.0));
    assert!(result.is_none());
    assert_eq!(0, left);
    assert_eq!(0, top);
}

#[test]
fn transform_to_mask_rotate_90() {
    let mut bitmap = DIBitmap::new();
    assert!(bitmap.create(2, 3, DibFormat::Mask8bpp));
    bitmap.writable_scanline(0)[..2].copy_from_slice(&[0x10, 0x20]);
    bitmap.writable_scanline(1)[..2].copy_from_slice(&[0x30, 0x40]);
    bitmap.writable_scanline(2)[..2].copy_from_slice(&[0x50, 0x60]);
    let dib: &dyn DIBBase = &bitmap;

    let (result, left, top) = dib.transform_to(&Matrix::new(0.0, 2.0, 3.0, 0.0, -5.0, 7.0));
    let result = result.expect("transformed");
    assert_eq!(-5, left);
    assert_eq!(7, top);
    assert_eq!(3, result.width());
    assert_eq!(2, result.height());
    assert_eq!(DibFormat::Mask8bpp, result.format());
    assert_eq!(&[0x50, 0x30, 0x10], &result.scanline(0)[..3]);
    assert_eq!(&[0x60, 0x40, 0x20], &result.scanline(1)[..3]);
}

#[test]
fn transform_to_bgra_scale_and_translate() {
    let mut bitmap = DIBitmap::new();
    assert!(bitmap.create(2, 1, DibFormat::Bgra));
    set_pixels_u32(&mut bitmap, 0, &[0xff112233, 0xff445566]);
    let dib: &dyn DIBBase = &bitmap;

    let (result, left, top) = dib.transform_to(&Matrix::new(4.0, 0.0, 0.0, -2.0, 10.0, 22.0));
    let result = result.expect("transformed");
    assert_eq!(10, left);
    assert_eq!(20, top);
    assert_eq!(4, result.width());
    assert_eq!(2, result.height());
    assert_eq!(DibFormat::Bgra, result.format());
    assert_eq!(
        vec![0xff112233, 0xff112233, 0xff445566, 0xff445566],
        pixels_u32(&result, 0)
    );
    assert_eq!(
        vec![0xff112233, 0xff112233, 0xff445566, 0xff445566],
        pixels_u32(&result, 1)
    );
}

#[test]
fn transform_to_nearly_singular_matrix() {
    const FORMATS: [DibFormat; 2] = [DibFormat::Mask8bpp, DibFormat::Bgra];

    for format in FORMATS {
        let mut bitmap = DIBitmap::new();
        assert!(bitmap.create(2, 2, format));
        bitmap.clear(0xff112233);
        let dib: &dyn DIBBase = &bitmap;

        let (result, left, top) =
            dib.transform_to(&Matrix::new(10.0, 10.0, 10.00001, 10.0, 0.0, 0.0));
        let result = result.expect("transformed");
        assert_eq!(0, left);
        assert_eq!(0, top);
        assert_eq!(21, result.width());
        assert_eq!(20, result.height());
        assert_eq!(format, result.format());
    }
}

/// `TEST(CFXImageTransformerTest, OverflowingDimensions)`
#[test]
fn overflowing_dimensions() {
    let mut bitmap = DIBitmap::new();
    assert!(bitmap.create(2, 2, DibFormat::Bgra));
    bitmap.clear(0xff112233);

    const CLIP: Rect = Rect::new(0, 0, 10, 10);
    let matrices = [
        // Normal stretch where -floorf(d) overflows int.
        Matrix::new(10.0, 0.0, 0.0, -2147483648.0, 0.0, 1000000000.0),
        // Normal stretch where -ceilf(d) equals INT_MIN.
        Matrix::new(10.0, 0.0, 0.0, 2147483648.0, 0.0, -1000000000.0),
        // Normal stretch where ceilf(a) overflows int.
        Matrix::new(2147483648.0, 0.0, 0.0, 10.0, -1000000000.0, 0.0),
        // Normal stretch where floorf(a) equals INT_MIN.
        Matrix::new(-2147483648.0, 0.0, 0.0, 10.0, 1000000000.0, 0.0),
        // Arbitrary transform where ceilf(hypotf(a, b)) overflows int.
        Matrix::new(1.6e9, 1.6e9, 0.0, 10.0, 0.0, 0.0),
        // Arbitrary transform where ceilf(hypotf(c, d)) overflows int.
        Matrix::new(10.0, 0.0, 1.6e9, 1.6e9, 0.0, 0.0),
    ];

    for matrix in &matrices {
        let mut transformer =
            ImageTransformer::new(&bitmap, matrix, ResampleOptions::new(), Some(&CLIP));
        assert!(!transformer.continue_(None));
        assert!(transformer.detach_bitmap().is_none());
    }
}
