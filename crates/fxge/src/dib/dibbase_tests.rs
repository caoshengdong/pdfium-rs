// Copyright 2020 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxge/dib/cfx_dibbase_unittest.cpp

//! The tests of `cfx_dibbase_unittest.cpp` that need neither the stretch
//! engine nor the image transformer. The others (`StretchTo*`,
//! `TransformTo*`, `CFXImageTransformerTest`) are in
//! `dibbase_stretch_tests.rs`.

use fxcrt::{Point, Size};

use crate::dib::{DIBitmap, DibFormat};

struct Input {
    src_top_left: Point,
    src_size: Size,
    dest_top_left: Point,
    overlap_size: Size,
}

struct Output {
    src_top_left: Point,
    dest_top_left: Point,
    overlap_size: Size,
}

const fn point(x: i32, y: i32) -> Point {
    Point { x, y }
}

const fn size(width: i32, height: i32) -> Size {
    Size { width, height }
}

#[track_caller]
fn run_overlap_rect_test(bitmap: &DIBitmap, input: &Input, expected_output: Option<&Output>) {
    // Initialize in-out parameters.
    let mut src_left = input.src_top_left.x;
    let mut src_top = input.src_top_left.y;
    let mut dest_left = input.dest_top_left.x;
    let mut dest_top = input.dest_top_left.y;
    let mut overlap_width = input.overlap_size.width;
    let mut overlap_height = input.overlap_size.height;

    let success = bitmap.get_overlap_rect(
        &mut dest_left,
        &mut dest_top,
        &mut overlap_width,
        &mut overlap_height,
        input.src_size.width,
        input.src_size.height,
        &mut src_left,
        &mut src_top,
        /*clip_rect=*/ None,
    );
    assert_eq!(expected_output.is_some(), success);

    if let Some(expected_output) = expected_output {
        assert_eq!(expected_output.src_top_left.x, src_left);
        assert_eq!(expected_output.src_top_left.y, src_top);
        assert_eq!(expected_output.dest_top_left.x, dest_left);
        assert_eq!(expected_output.dest_top_left.y, dest_top);
        assert_eq!(expected_output.overlap_size.width, overlap_width);
        assert_eq!(expected_output.overlap_size.height, overlap_height);
    }
}

fn bitmap_400_300() -> DIBitmap {
    let mut bitmap = DIBitmap::new();
    assert!(bitmap.create(400, 300, DibFormat::Rgb1bpp));
    bitmap
}

/// The pixels of a 32-bit scanline as the `uint32_t` the original reads
/// them as.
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
fn get_overlap_rect_trivial_overlap() {
    let bitmap = bitmap_400_300();

    let input = Input {
        src_top_left: point(0, 0),
        src_size: size(400, 300),
        dest_top_left: point(0, 0),
        overlap_size: size(400, 300),
    };
    let expected_output = Output {
        src_top_left: point(0, 0),
        dest_top_left: point(0, 0),
        overlap_size: size(400, 300),
    };
    run_overlap_rect_test(&bitmap, &input, Some(&expected_output));
}

#[test]
fn get_overlap_rect_overlap_no_limit() {
    let bitmap = bitmap_400_300();

    let input = Input {
        src_top_left: point(35, 41),
        src_size: size(400, 300),
        dest_top_left: point(123, 137),
        overlap_size: size(200, 100),
    };
    let expected_output = Output {
        src_top_left: point(35, 41),
        dest_top_left: point(123, 137),
        overlap_size: size(200, 100),
    };
    run_overlap_rect_test(&bitmap, &input, Some(&expected_output));
}

#[test]
fn get_overlap_rect_overlap_limited_by_source() {
    let bitmap = bitmap_400_300();

    let input = Input {
        src_top_left: point(141, 154),
        src_size: size(400, 300),
        dest_top_left: point(35, 41),
        overlap_size: size(270, 160),
    };
    let expected_output = Output {
        src_top_left: point(141, 154),
        dest_top_left: point(35, 41),
        overlap_size: size(259, 146),
    };
    run_overlap_rect_test(&bitmap, &input, Some(&expected_output));
}

#[test]
fn get_overlap_rect_overlap_limited_by_destination() {
    let bitmap = bitmap_400_300();

    let input = Input {
        src_top_left: point(35, 41),
        src_size: size(400, 300),
        dest_top_left: point(123, 137),
        overlap_size: size(280, 170),
    };
    let expected_output = Output {
        src_top_left: point(35, 41),
        dest_top_left: point(123, 137),
        overlap_size: size(277, 163),
    };
    run_overlap_rect_test(&bitmap, &input, Some(&expected_output));
}

#[test]
fn get_overlap_rect_bad_inputs() {
    let bitmap = bitmap_400_300();

    let empty_inputs = [
        // Empty source rect.
        Input {
            src_top_left: point(0, 0),
            src_size: size(0, 0),
            dest_top_left: point(0, 0),
            overlap_size: size(400, 300),
        },
        // Empty overlap size.
        Input {
            src_top_left: point(0, 0),
            src_size: size(400, 300),
            dest_top_left: point(0, 0),
            overlap_size: size(0, 0),
        },
        // Source out of bounds on x-axis.
        Input {
            src_top_left: point(-400, 0),
            src_size: size(400, 300),
            dest_top_left: point(0, 0),
            overlap_size: size(400, 300),
        },
    ];
    for input in &empty_inputs {
        run_overlap_rect_test(&bitmap, input, /*expected_output=*/ None);
    }

    let out_of_bound_inputs = [
        // Source out of bounds on x-axis.
        Input {
            src_top_left: point(400, 0),
            src_size: size(400, 300),
            dest_top_left: point(0, 0),
            overlap_size: size(400, 300),
        },
        // Source out of bounds on y-axis.
        Input {
            src_top_left: point(0, 300),
            src_size: size(400, 300),
            dest_top_left: point(0, 0),
            overlap_size: size(400, 300),
        },
        // Source out of bounds on y-axis.
        Input {
            src_top_left: point(0, -300),
            src_size: size(400, 300),
            dest_top_left: point(0, 0),
            overlap_size: size(400, 300),
        },
        // Destination out of bounds on x-axis.
        Input {
            src_top_left: point(0, 0),
            src_size: size(400, 300),
            dest_top_left: point(-400, 0),
            overlap_size: size(400, 300),
        },
        // Destination out of bounds on x-axis.
        Input {
            src_top_left: point(0, 0),
            src_size: size(400, 300),
            dest_top_left: point(400, 0),
            overlap_size: size(400, 300),
        },
        // Destination out of bounds on y-axis.
        Input {
            src_top_left: point(0, 0),
            src_size: size(400, 300),
            dest_top_left: point(0, -300),
            overlap_size: size(400, 300),
        },
        // Destination out of bounds on y-axis.
        Input {
            src_top_left: point(0, 0),
            src_size: size(400, 300),
            dest_top_left: point(0, 300),
            overlap_size: size(400, 300),
        },
    ];
    for input in &out_of_bound_inputs {
        run_overlap_rect_test(&bitmap, input, /*expected_output=*/ None);
    }
}

#[test]
fn swap_xy_8bpp() {
    let mut src = DIBitmap::new();
    assert!(src.create(3, 2, DibFormat::Mask8bpp));
    src.writable_scanline(0)[..3].copy_from_slice(&[10, 20, 30]);
    src.writable_scanline(1)[..3].copy_from_slice(&[40, 50, 60]);

    let ff = src.swap_xy(false, false).expect("swapped");
    assert_eq!(2, ff.width());
    assert_eq!(3, ff.height());
    assert_eq!(10, ff.scanline(0)[0]);
    assert_eq!(40, ff.scanline(0)[1]);
    assert_eq!(20, ff.scanline(1)[0]);
    assert_eq!(50, ff.scanline(1)[1]);
    assert_eq!(30, ff.scanline(2)[0]);
    assert_eq!(60, ff.scanline(2)[1]);

    let tf = src.swap_xy(true, false).expect("swapped");
    assert_eq!(2, tf.width());
    assert_eq!(3, tf.height());
    assert_eq!(40, tf.scanline(0)[0]);
    assert_eq!(10, tf.scanline(0)[1]);
    assert_eq!(50, tf.scanline(1)[0]);
    assert_eq!(20, tf.scanline(1)[1]);
    assert_eq!(60, tf.scanline(2)[0]);
    assert_eq!(30, tf.scanline(2)[1]);

    let ft = src.swap_xy(false, true).expect("swapped");
    assert_eq!(2, ft.width());
    assert_eq!(3, ft.height());
    assert_eq!(30, ft.scanline(0)[0]);
    assert_eq!(60, ft.scanline(0)[1]);
    assert_eq!(20, ft.scanline(1)[0]);
    assert_eq!(50, ft.scanline(1)[1]);
    assert_eq!(10, ft.scanline(2)[0]);
    assert_eq!(40, ft.scanline(2)[1]);

    let tt = src.swap_xy(true, true).expect("swapped");
    assert_eq!(2, tt.width());
    assert_eq!(3, tt.height());
    assert_eq!(60, tt.scanline(0)[0]);
    assert_eq!(30, tt.scanline(0)[1]);
    assert_eq!(50, tt.scanline(1)[0]);
    assert_eq!(20, tt.scanline(1)[1]);
    assert_eq!(40, tt.scanline(2)[0]);
    assert_eq!(10, tt.scanline(2)[1]);
}

#[test]
fn swap_xy_32bpp() {
    let mut src = DIBitmap::new();
    assert!(src.create(3, 2, DibFormat::Bgra));
    set_pixels_u32(&mut src, 0, &[0x11223301, 0x11223302, 0x11223303]);
    set_pixels_u32(&mut src, 1, &[0x44556604, 0x44556605, 0x44556606]);

    let ff = src.swap_xy(false, false).expect("swapped");
    assert_eq!(2, ff.width());
    assert_eq!(3, ff.height());
    assert_eq!(vec![0x11223301, 0x44556604], pixels_u32(&ff, 0));
    assert_eq!(vec![0x11223302, 0x44556605], pixels_u32(&ff, 1));
    assert_eq!(vec![0x11223303, 0x44556606], pixels_u32(&ff, 2));

    let tf = src.swap_xy(true, false).expect("swapped");
    assert_eq!(2, tf.width());
    assert_eq!(3, tf.height());
    assert_eq!(vec![0x44556604, 0x11223301], pixels_u32(&tf, 0));
    assert_eq!(vec![0x44556605, 0x11223302], pixels_u32(&tf, 1));
    assert_eq!(vec![0x44556606, 0x11223303], pixels_u32(&tf, 2));

    let ft = src.swap_xy(false, true).expect("swapped");
    assert_eq!(2, ft.width());
    assert_eq!(3, ft.height());
    assert_eq!(vec![0x11223303, 0x44556606], pixels_u32(&ft, 0));
    assert_eq!(vec![0x11223302, 0x44556605], pixels_u32(&ft, 1));
    assert_eq!(vec![0x11223301, 0x44556604], pixels_u32(&ft, 2));

    let tt = src.swap_xy(true, true).expect("swapped");
    assert_eq!(2, tt.width());
    assert_eq!(3, tt.height());
    assert_eq!(vec![0x44556606, 0x11223303], pixels_u32(&tt, 0));
    assert_eq!(vec![0x44556605, 0x11223302], pixels_u32(&tt, 1));
    assert_eq!(vec![0x44556604, 0x11223301], pixels_u32(&tt, 2));
}

#[test]
fn clone_alpha_mask() {
    let mut src = DIBitmap::new();
    assert!(src.create(2, 1, DibFormat::Bgra));
    // Blue, green, red, alpha.
    src.writable_scanline(0)[..8].copy_from_slice(&[1, 2, 3, 0xaa, 4, 5, 6, 0x55]);

    let mask = src.clone_alpha_mask().expect("mask");
    assert_eq!(2, mask.width());
    assert_eq!(1, mask.height());
    assert_eq!(DibFormat::Mask8bpp, mask.format());
    assert_eq!(0xaa, mask.scanline(0)[0]);
    assert_eq!(0x55, mask.scanline(0)[1]);
}

#[test]
fn convert_to_bgr_from_bgra() {
    let mut src = DIBitmap::new();
    assert!(src.create(2, 1, DibFormat::Bgra));
    // Blue, green, red, alpha.
    src.writable_scanline(0)[..8].copy_from_slice(&[10, 20, 30, 0x80, 40, 50, 60, 0xff]);

    let bgr = src.convert_to(DibFormat::Bgr).expect("converted");
    assert_eq!(2, bgr.width());
    assert_eq!(1, bgr.height());
    assert_eq!(DibFormat::Bgr, bgr.format());
    let bgr_row = bgr.scanline(0);
    // Blue, green, red of the two pixels.
    assert_eq!(&[10, 20, 30, 40, 50, 60], &bgr_row[..6]);
}
