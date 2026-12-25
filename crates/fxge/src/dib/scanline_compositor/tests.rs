// Copyright 2024 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxge/dib/cfx_scanlinecompositor_unittest.cpp

//! The unit tests of the original, without those of the Skia build
//! (`CompositeRgbBitmapLineBgraPremul*`).
//!
//! `ScanlineCompositorSimdTest` calls the Highway kernels directly. The port
//! has the scalar rows those kernels are bit-exact with, so here its tests
//! call these rows: the kernels' contract, re-derived by the tests as in the
//! original, is checked on the code that the port runs in their place.

use super::rows;
use super::*;
use crate::dib::fx_dib::alpha_merge;

/// `FX_BGRA_STRUCT<uint8_t>` as its bytes.
type Bgra = [u8; 4];

/// `{.blue = ..., .green = ..., .red = ..., .alpha = ...}`
const fn bgra(blue: u8, green: u8, red: u8, alpha: u8) -> Bgra {
    [blue, green, red, alpha]
}

/// `kDestScan`
const DEST_SCAN: [Bgra; 8] = [
    bgra(255, 100, 0, 0),
    bgra(255, 100, 0, 0),
    bgra(255, 100, 0, 255),
    bgra(255, 100, 0, 255),
    bgra(255, 100, 0, 100),
    bgra(255, 100, 0, 100),
    bgra(255, 100, 0, 200),
    bgra(255, 100, 0, 200),
];
/// `kSrcScan1`
const SRC_SCAN1: [Bgra; 8] = [
    bgra(255, 100, 0, 0),
    bgra(255, 100, 0, 255),
    bgra(255, 100, 0, 0),
    bgra(255, 100, 0, 255),
    bgra(255, 100, 0, 100),
    bgra(255, 100, 0, 200),
    bgra(255, 100, 0, 100),
    bgra(255, 100, 0, 200),
];
/// `kSrcScan2`
const SRC_SCAN2: [Bgra; 8] = [
    bgra(100, 0, 255, 0),
    bgra(100, 0, 255, 255),
    bgra(100, 0, 255, 0),
    bgra(100, 0, 255, 255),
    bgra(100, 0, 255, 100),
    bgra(100, 0, 255, 200),
    bgra(100, 0, 255, 100),
    bgra(100, 0, 255, 200),
];
/// `kSrcScan3`
const SRC_SCAN3: [Bgra; 8] = [
    bgra(0, 255, 100, 0),
    bgra(0, 255, 100, 255),
    bgra(0, 255, 100, 0),
    bgra(0, 255, 100, 255),
    bgra(0, 255, 100, 100),
    bgra(0, 255, 100, 200),
    bgra(0, 255, 100, 100),
    bgra(0, 255, 100, 200),
];

/// `RunTest`
fn run_test(compositor: &ScanlineCompositor, src_span: &[Bgra; 8], expectations: &[Bgra; 8]) {
    let mut dest_scan = DEST_SCAN;
    let width = dest_scan.len() as i32;
    compositor.composite_rgb_bitmap_line(
        dest_scan.as_flattened_mut(),
        src_span.as_flattened(),
        width,
        None,
    );
    assert_eq!(&dest_scan, expectations);
}

/// `RefBgra2Bgra`: independent re-derivation of `CompositeRowBgra2BgraSimd`'s
/// contract (`AlphaUnion()`/`AlphaMerge()`, fx_dib.h); not copied from the
/// kernel.
fn ref_bgra2bgra(src: &Bgra, back: &Bgra) -> Bgra {
    if back[3] == 0 {
        return *src;
    }
    if src[3] == 0 {
        return *back;
    }
    let (back_alpha, src_alpha) = (i32::from(back[3]), i32::from(src[3]));
    let dest_alpha = back_alpha + src_alpha - back_alpha * src_alpha / 255;
    let ratio = src_alpha * 255 / dest_alpha;
    bgra(
        alpha_merge(i32::from(back[0]), i32::from(src[0]), ratio) as u8,
        alpha_merge(i32::from(back[1]), i32::from(src[1]), ratio) as u8,
        alpha_merge(i32::from(back[2]), i32::from(src[2]), ratio) as u8,
        dest_alpha as u8,
    )
}

/// `CheckBgra2Bgra`
fn check_bgra2bgra(width: usize) {
    // alpha cycle; dest phase `(i / 4) % 4`
    const ALPHA_CYCLE: [u8; 4] = [0, 255, 100, 200];
    let mut src = vec![[0u8; 4]; width];
    let mut dest = vec![[0u8; 4]; width];
    for i in 0..width {
        // per 32 px: [0,16) src a in {0,255} -> all-copy/keep fast path;
        // [16,32) mid a -> divide path, incl. mid-over-mid
        let src_a = if i % 32 < 16 {
            if i & 1 != 0 { 255 } else { 0 }
        } else {
            ALPHA_CYCLE[i % 4]
        };
        src[i] = bgra(
            (i * 7 + 1) as u8,
            (i * 13 + 2) as u8,
            (i * 29 + 3) as u8,
            src_a,
        );
        dest[i] = bgra(
            (i * 31 + 5) as u8,
            (i * 17 + 7) as u8,
            (i * 11 + 9) as u8,
            ALPHA_CYCLE[(i / 4) % 4],
        );
    }
    let expected: Vec<Bgra> = src
        .iter()
        .zip(&dest)
        .map(|(input, back)| ref_bgra2bgra(input, back))
        .collect();
    // `CompositeRowBgra2BgraSimd(src, dest)`
    rows::composite_row_bgra2bgra::<false>(&src, None, &mut dest, BlendMode::Normal);
    for i in 0..width {
        assert_eq!(expected[i], dest[i], "width {width} pixel {i}");
    }
}

/// `CheckBgra2BgrxForceOpaque`
fn check_bgra2bgrx_force_opaque(width: usize) {
    let mut src = vec![[0u8; 4]; width];
    for (i, pixel) in src.iter_mut().enumerate() {
        // src alpha ignored
        *pixel = bgra(
            (i * 5 + 1) as u8,
            (i * 9 + 2) as u8,
            (i * 19 + 3) as u8,
            (i * 3 + 4) as u8,
        );
    }
    // sentinel dest; expect src.rgb, alpha 0xFF
    let mut dest = vec![bgra(0xAA, 0xAA, 0xAA, 0xAA); width];
    // `CompositeRowBgra2BgrxForceOpaqueSimd(src, dest)`
    rows::composite_row_bgr2bgra_no_blend_no_clip::<false>(&mut dest, src.as_flattened(), 4);
    for i in 0..width {
        let want = bgra(src[i][0], src[i][1], src[i][2], 255);
        assert_eq!(want, dest[i], "width {width} pixel {i}");
    }
}

/// `CheckBgra2Mask`
fn check_bgra2mask(width: usize, with_clip: bool, offset: usize) {
    // Byte offsets exercise unaligned BGRA loads as well as narrow mask
    // loads.
    let mut src_storage = vec![0xA5u8; width * 4 + offset + 1];
    let mut clip_storage = vec![0xA5u8; width + offset + 1];
    let mut dest_storage = vec![0xA5u8; width + offset + 1];
    let mut expected = dest_storage.clone();
    for i in 0..width {
        let alpha = (i * 37 + 1) as u8;
        src_storage[offset + i * 4..offset + i * 4 + 4].copy_from_slice(&bgra(
            (i * 7) as u8,
            (i * 11) as u8,
            (i * 17) as u8,
            alpha,
        ));
        if with_clip {
            clip_storage[offset + i] = (i * 53 + 9) as u8;
        }
        let back = (i * 19 + 2) as u8;
        dest_storage[offset + i] = back;
        let clip = if with_clip {
            u32::from(clip_storage[offset + i])
        } else {
            255
        };
        let alpha = u32::from(alpha) * clip / 255;
        let back = u32::from(back);
        expected[offset + i] = (back + alpha - back * alpha / 255) as u8;
    }
    let mut via_public = dest_storage.clone();
    let original_src = src_storage.clone();
    let original_clip = clip_storage.clone();
    let src = &src_storage[offset..offset + width * 4];
    let clip = with_clip.then(|| &clip_storage[offset..offset + width]);
    // `CompositeRowBgra2MaskSimd(src, clip, dest)`
    rows::composite_row_bgra2mask(
        rows::first_pixels::<4>(src, width),
        clip,
        &mut dest_storage[offset..offset + width],
    );
    assert_eq!(dest_storage, expected, "width={width} offset={offset}");
    let mut compositor = ScanlineCompositor::new();
    assert!(compositor.init(
        DibFormat::Mask8bpp,
        DibFormat::Bgra,
        &[],
        0,
        BlendMode::Normal,
        false
    ));
    compositor.composite_rgb_bitmap_line(
        &mut via_public[offset..offset + width],
        src,
        width as i32,
        clip,
    );
    assert_eq!(via_public, expected, "width={width} offset={offset}");
    assert_eq!(src_storage, original_src);
    assert_eq!(clip_storage, original_clip);
}

#[test]
fn scanline_compositor_test_composite_rgb_bitmap_line_bgra_normal() {
    let mut compositor = ScanlineCompositor::new();
    assert!(compositor.init(
        /*dest_format=*/ DibFormat::Bgra,
        /*src_format=*/ DibFormat::Bgra,
        /*src_palette=*/ &[],
        /*mask_color=*/ 0,
        /*blend_type=*/ BlendMode::Normal,
        /*rgb_byte_order=*/ false,
    ));

    const EXPECTATIONS1: [Bgra; 8] = [
        bgra(255, 100, 0, 0),
        bgra(255, 100, 0, 255),
        bgra(255, 100, 0, 255),
        bgra(255, 100, 0, 255),
        bgra(255, 100, 0, 161),
        bgra(255, 100, 0, 222),
        bgra(255, 100, 0, 222),
        bgra(255, 100, 0, 244),
    ];
    run_test(&compositor, &SRC_SCAN1, &EXPECTATIONS1);
    const EXPECTATIONS2: [Bgra; 8] = [
        bgra(100, 0, 255, 0),
        bgra(100, 0, 255, 255),
        bgra(255, 100, 0, 255),
        bgra(100, 0, 255, 255),
        bgra(158, 38, 158, 161),
        bgra(115, 10, 229, 222),
        bgra(185, 55, 114, 222),
        bgra(127, 18, 209, 244),
    ];
    run_test(&compositor, &SRC_SCAN2, &EXPECTATIONS2);
    const EXPECTATIONS3: [Bgra; 8] = [
        bgra(0, 255, 100, 0),
        bgra(0, 255, 100, 255),
        bgra(255, 100, 0, 255),
        bgra(0, 255, 100, 255),
        bgra(97, 196, 61, 161),
        bgra(26, 239, 89, 222),
        bgra(141, 169, 44, 222),
        bgra(46, 227, 81, 244),
    ];
    run_test(&compositor, &SRC_SCAN3, &EXPECTATIONS3);
}

#[test]
fn scanline_compositor_test_composite_rgb_bitmap_line_bgra_screen() {
    let mut compositor = ScanlineCompositor::new();
    assert!(compositor.init(
        /*dest_format=*/ DibFormat::Bgra,
        /*src_format=*/ DibFormat::Bgra,
        /*src_palette=*/ &[],
        /*mask_color=*/ 0,
        /*blend_type=*/ BlendMode::Screen,
        /*rgb_byte_order=*/ false,
    ));

    const EXPECTATIONS1: [Bgra; 8] = [
        bgra(255, 100, 0, 0),
        bgra(255, 100, 0, 255),
        bgra(255, 100, 0, 255),
        bgra(255, 161, 0, 255),
        bgra(255, 114, 0, 161),
        bgra(255, 120, 0, 222),
        bgra(255, 121, 0, 222),
        bgra(255, 138, 0, 244),
    ];
    run_test(&compositor, &SRC_SCAN1, &EXPECTATIONS1);
    const EXPECTATIONS2: [Bgra; 8] = [
        bgra(100, 0, 255, 0),
        bgra(100, 0, 255, 255),
        bgra(255, 100, 0, 255),
        bgra(255, 100, 255, 255),
        bgra(196, 62, 158, 161),
        bgra(169, 45, 229, 222),
        bgra(239, 90, 114, 222),
        bgra(227, 81, 209, 244),
    ];
    run_test(&compositor, &SRC_SCAN2, &EXPECTATIONS2);
    const EXPECTATIONS3: [Bgra; 8] = [
        bgra(0, 255, 100, 0),
        bgra(0, 255, 100, 255),
        bgra(255, 100, 0, 255),
        bgra(255, 255, 100, 255),
        bgra(158, 196, 61, 161),
        bgra(115, 239, 89, 222),
        bgra(230, 169, 44, 222),
        bgra(209, 227, 81, 244),
    ];
    run_test(&compositor, &SRC_SCAN3, &EXPECTATIONS3);
}

#[test]
fn scanline_compositor_test_composite_rgb_bitmap_line_bgra_darken() {
    let mut compositor = ScanlineCompositor::new();
    assert!(compositor.init(
        /*dest_format=*/ DibFormat::Bgra,
        /*src_format=*/ DibFormat::Bgra,
        /*src_palette=*/ &[],
        /*mask_color=*/ 0,
        /*blend_type=*/ BlendMode::Darken,
        /*rgb_byte_order=*/ false,
    ));

    const EXPECTATIONS1: [Bgra; 8] = [
        bgra(255, 100, 0, 0),
        bgra(255, 100, 0, 255),
        bgra(255, 100, 0, 255),
        bgra(255, 100, 0, 255),
        bgra(255, 100, 0, 161),
        bgra(255, 100, 0, 222),
        bgra(255, 100, 0, 222),
        bgra(255, 100, 0, 244),
    ];
    run_test(&compositor, &SRC_SCAN1, &EXPECTATIONS1);
    const EXPECTATIONS2: [Bgra; 8] = [
        bgra(100, 0, 255, 0),
        bgra(100, 0, 255, 255),
        bgra(255, 100, 0, 255),
        bgra(100, 0, 0, 255),
        bgra(158, 38, 96, 161),
        bgra(115, 10, 139, 222),
        bgra(185, 55, 24, 222),
        bgra(127, 18, 45, 244),
    ];
    run_test(&compositor, &SRC_SCAN2, &EXPECTATIONS2);
    const EXPECTATIONS3: [Bgra; 8] = [
        bgra(0, 255, 100, 0),
        bgra(0, 255, 100, 255),
        bgra(255, 100, 0, 255),
        bgra(0, 100, 0, 255),
        bgra(97, 158, 37, 161),
        bgra(26, 184, 53, 222),
        bgra(141, 114, 9, 222),
        bgra(46, 127, 17, 244),
    ];
    run_test(&compositor, &SRC_SCAN3, &EXPECTATIONS3);
}

#[test]
fn scanline_compositor_test_composite_rgb_bitmap_line_bgra_soft_light() {
    let mut compositor = ScanlineCompositor::new();
    assert!(compositor.init(
        /*dest_format=*/ DibFormat::Bgra,
        /*src_format=*/ DibFormat::Bgra,
        /*src_palette=*/ &[],
        /*mask_color=*/ 0,
        /*blend_type=*/ BlendMode::SoftLight,
        /*rgb_byte_order=*/ false,
    ));

    const EXPECTATIONS1: [Bgra; 8] = [
        bgra(255, 100, 0, 0),
        bgra(255, 100, 0, 255),
        bgra(255, 100, 0, 255),
        bgra(255, 87, 0, 255),
        bgra(255, 96, 0, 161),
        bgra(255, 94, 0, 222),
        bgra(255, 95, 0, 222),
        bgra(255, 90, 0, 244),
    ];
    run_test(&compositor, &SRC_SCAN1, &EXPECTATIONS1);
    const EXPECTATIONS2: [Bgra; 8] = [
        bgra(100, 0, 255, 0),
        bgra(100, 0, 255, 255),
        bgra(255, 100, 0, 255),
        bgra(255, 40, 0, 255),
        bgra(196, 47, 96, 161),
        bgra(169, 23, 139, 222),
        bgra(239, 69, 24, 222),
        bgra(227, 43, 45, 244),
    ];
    run_test(&compositor, &SRC_SCAN2, &EXPECTATIONS2);
    const EXPECTATIONS3: [Bgra; 8] = [
        bgra(0, 255, 100, 0),
        bgra(0, 255, 100, 255),
        bgra(255, 100, 0, 255),
        bgra(255, 160, 0, 255),
        bgra(158, 172, 37, 161),
        bgra(115, 205, 53, 222),
        bgra(230, 135, 9, 222),
        bgra(209, 165, 17, 244),
    ];
    run_test(&compositor, &SRC_SCAN3, &EXPECTATIONS3);
}

#[test]
fn scanline_compositor_test_composite_rgb_bitmap_line_bgra_hue() {
    let mut compositor = ScanlineCompositor::new();
    assert!(compositor.init(
        /*dest_format=*/ DibFormat::Bgra,
        /*src_format=*/ DibFormat::Bgra,
        /*src_palette=*/ &[],
        /*mask_color=*/ 0,
        /*blend_type=*/ BlendMode::Hue,
        /*rgb_byte_order=*/ false,
    ));

    const EXPECTATIONS1: [Bgra; 8] = [
        bgra(255, 100, 0, 0),
        bgra(255, 100, 0, 255),
        bgra(255, 100, 0, 255),
        bgra(255, 100, 0, 255),
        bgra(255, 100, 0, 161),
        bgra(255, 100, 0, 222),
        bgra(255, 100, 0, 222),
        bgra(255, 100, 0, 244),
    ];
    run_test(&compositor, &SRC_SCAN1, &EXPECTATIONS1);
    const EXPECTATIONS2: [Bgra; 8] = [
        bgra(100, 0, 255, 0),
        bgra(100, 0, 255, 255),
        bgra(255, 100, 0, 255),
        bgra(100, 0, 255, 255),
        bgra(158, 38, 158, 161),
        bgra(115, 10, 229, 222),
        bgra(185, 55, 114, 222),
        bgra(127, 18, 209, 244),
    ];
    run_test(&compositor, &SRC_SCAN2, &EXPECTATIONS2);
    const EXPECTATIONS3: [Bgra; 8] = [
        bgra(0, 255, 100, 0),
        bgra(0, 255, 100, 255),
        bgra(255, 100, 0, 255),
        bgra(0, 123, 49, 255),
        bgra(97, 163, 49, 161),
        bgra(26, 192, 71, 222),
        bgra(141, 122, 26, 222),
        bgra(46, 141, 49, 244),
    ];
    run_test(&compositor, &SRC_SCAN3, &EXPECTATIONS3);
}

#[test]
fn scanline_compositor_test_composite_rgb_bitmap_line_bgra_saturation() {
    let mut compositor = ScanlineCompositor::new();
    assert!(compositor.init(
        /*dest_format=*/ DibFormat::Bgra,
        /*src_format=*/ DibFormat::Bgra,
        /*src_palette=*/ &[],
        /*mask_color=*/ 0,
        /*blend_type=*/ BlendMode::Saturation,
        /*rgb_byte_order=*/ false,
    ));

    const EXPECTATIONS1: [Bgra; 8] = [
        bgra(255, 100, 0, 0),
        bgra(255, 100, 0, 255),
        bgra(255, 100, 0, 255),
        bgra(255, 100, 0, 255),
        bgra(255, 100, 0, 161),
        bgra(255, 100, 0, 222),
        bgra(255, 100, 0, 222),
        bgra(255, 100, 0, 244),
    ];
    run_test(&compositor, &SRC_SCAN1, &EXPECTATIONS1);
    const EXPECTATIONS2: [Bgra; 8] = [
        bgra(100, 0, 255, 0),
        bgra(100, 0, 255, 255),
        bgra(255, 100, 0, 255),
        bgra(255, 100, 0, 255),
        bgra(196, 62, 96, 161),
        bgra(169, 45, 139, 222),
        bgra(239, 90, 24, 222),
        bgra(227, 81, 45, 244),
    ];
    run_test(&compositor, &SRC_SCAN2, &EXPECTATIONS2);
    const EXPECTATIONS3: [Bgra; 8] = [
        bgra(0, 255, 100, 0),
        bgra(0, 255, 100, 255),
        bgra(255, 100, 0, 255),
        bgra(255, 100, 0, 255),
        bgra(158, 158, 37, 161),
        bgra(115, 184, 53, 222),
        bgra(230, 114, 9, 222),
        bgra(209, 127, 17, 244),
    ];
    run_test(&compositor, &SRC_SCAN3, &EXPECTATIONS3);
}

#[test]
fn scanline_compositor_test_composite_rgb_bitmap_line_bgra_color() {
    let mut compositor = ScanlineCompositor::new();
    assert!(compositor.init(
        /*dest_format=*/ DibFormat::Bgra,
        /*src_format=*/ DibFormat::Bgra,
        /*src_palette=*/ &[],
        /*mask_color=*/ 0,
        /*blend_type=*/ BlendMode::Color,
        /*rgb_byte_order=*/ false,
    ));

    const EXPECTATIONS1: [Bgra; 8] = [
        bgra(255, 100, 0, 0),
        bgra(255, 100, 0, 255),
        bgra(255, 100, 0, 255),
        bgra(255, 100, 0, 255),
        bgra(255, 100, 0, 161),
        bgra(255, 100, 0, 222),
        bgra(255, 100, 0, 222),
        bgra(255, 100, 0, 244),
    ];
    run_test(&compositor, &SRC_SCAN1, &EXPECTATIONS1);
    const EXPECTATIONS2: [Bgra; 8] = [
        bgra(100, 0, 255, 0),
        bgra(100, 0, 255, 255),
        bgra(255, 100, 0, 255),
        bgra(100, 0, 255, 255),
        bgra(158, 38, 158, 161),
        bgra(115, 10, 229, 222),
        bgra(185, 55, 114, 222),
        bgra(127, 18, 209, 244),
    ];
    run_test(&compositor, &SRC_SCAN2, &EXPECTATIONS2);
    const EXPECTATIONS3: [Bgra; 8] = [
        bgra(0, 255, 100, 0),
        bgra(0, 255, 100, 255),
        bgra(255, 100, 0, 255),
        bgra(0, 123, 49, 255),
        bgra(97, 163, 49, 161),
        bgra(26, 192, 71, 222),
        bgra(141, 122, 26, 222),
        bgra(46, 141, 49, 244),
    ];
    run_test(&compositor, &SRC_SCAN3, &EXPECTATIONS3);
}

#[test]
fn scanline_compositor_test_composite_rgb_bitmap_line_bgra_luminosity() {
    let mut compositor = ScanlineCompositor::new();
    assert!(compositor.init(
        /*dest_format=*/ DibFormat::Bgra,
        /*src_format=*/ DibFormat::Bgra,
        /*src_palette=*/ &[],
        /*mask_color=*/ 0,
        /*blend_type=*/ BlendMode::Luminosity,
        /*rgb_byte_order=*/ false,
    ));

    const EXPECTATIONS1: [Bgra; 8] = [
        bgra(255, 100, 0, 0),
        bgra(255, 100, 0, 255),
        bgra(255, 100, 0, 255),
        bgra(255, 100, 0, 255),
        bgra(255, 100, 0, 161),
        bgra(255, 100, 0, 222),
        bgra(255, 100, 0, 222),
        bgra(255, 100, 0, 244),
    ];
    run_test(&compositor, &SRC_SCAN1, &EXPECTATIONS1);
    const EXPECTATIONS2: [Bgra; 8] = [
        bgra(100, 0, 255, 0),
        bgra(100, 0, 255, 255),
        bgra(255, 100, 0, 255),
        bgra(255, 100, 0, 255),
        bgra(196, 62, 96, 161),
        bgra(169, 45, 139, 222),
        bgra(239, 90, 24, 222),
        bgra(227, 81, 45, 244),
    ];
    run_test(&compositor, &SRC_SCAN2, &EXPECTATIONS2);
    const EXPECTATIONS3: [Bgra; 8] = [
        bgra(0, 255, 100, 0),
        bgra(0, 255, 100, 255),
        bgra(255, 100, 0, 255),
        bgra(255, 185, 142, 255),
        bgra(158, 178, 71, 161),
        bgra(115, 214, 104, 222),
        bgra(230, 144, 59, 222),
        bgra(209, 181, 108, 244),
    ];
    run_test(&compositor, &SRC_SCAN3, &EXPECTATIONS3);
}

#[test]
fn scanline_compositor_test_composite_rgb_bitmap_line_bgr_to_bgra_normal() {
    const BGR_SRC: [[u8; 3]; 5] = [
        [10, 20, 30],
        [40, 50, 60],
        [70, 80, 90],
        [100, 110, 120],
        [130, 140, 150],
    ];

    {
        let mut compositor = ScanlineCompositor::new();
        assert!(compositor.init(
            /*dest_format=*/ DibFormat::Bgra,
            /*src_format=*/ DibFormat::Bgr,
            /*src_palette=*/ &[],
            /*mask_color=*/ 0,
            /*blend_type=*/ BlendMode::Normal,
            /*rgb_byte_order=*/ false,
        ));
        let mut dest_scan = [[0u8; 4]; 5];
        let width = dest_scan.len() as i32;
        compositor.composite_rgb_bitmap_line(
            dest_scan.as_flattened_mut(),
            BGR_SRC.as_flattened(),
            width,
            None,
        );
        const EXPECTED_BGRA: [Bgra; 5] = [
            bgra(10, 20, 30, 255),
            bgra(40, 50, 60, 255),
            bgra(70, 80, 90, 255),
            bgra(100, 110, 120, 255),
            bgra(130, 140, 150, 255),
        ];
        assert_eq!(dest_scan, EXPECTED_BGRA);
    }

    {
        let mut compositor = ScanlineCompositor::new();
        assert!(compositor.init(
            /*dest_format=*/ DibFormat::Bgra,
            /*src_format=*/ DibFormat::Bgr,
            /*src_palette=*/ &[],
            /*mask_color=*/ 0,
            /*blend_type=*/ BlendMode::Normal,
            /*rgb_byte_order=*/ true,
        ));
        let mut dest_scan = [[0u8; 4]; 5];
        let width = dest_scan.len() as i32;
        compositor.composite_rgb_bitmap_line(
            dest_scan.as_flattened_mut(),
            BGR_SRC.as_flattened(),
            width,
            None,
        );
        const EXPECTED_RGBA: [Bgra; 5] = [
            bgra(30, 20, 10, 255),
            bgra(60, 50, 40, 255),
            bgra(90, 80, 70, 255),
            bgra(120, 110, 100, 255),
            bgra(150, 140, 130, 255),
        ];
        assert_eq!(dest_scan, EXPECTED_RGBA);
    }
}

// Vector body + sub-vector tail across widths spanning the SSE4/AVX2/AVX-512
// lane counts (4/8/16).
#[test]
fn scanline_compositor_simd_test_bgra2bgra_matches_scalar() {
    for width in [
        1, 2, 3, 4, 5, 6, 7, 8, 9, 15, 16, 17, 31, 32, 33, 63, 64, 65, 100, 257,
    ] {
        check_bgra2bgra(width);
    }
}

// Opaque copy: rgb preserved, alpha forced 0xFF, across vector/tail widths.
#[test]
fn scanline_compositor_simd_test_bgra2bgrx_force_opaque_matches_scalar() {
    for width in [
        1, 2, 3, 4, 5, 6, 7, 8, 9, 15, 16, 17, 31, 32, 33, 63, 64, 65, 100, 257,
    ] {
        check_bgra2bgrx_force_opaque(width);
    }
}

#[test]
fn scanline_compositor_simd_test_bgra2mask_matches_scalar() {
    for width in [
        0, 1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 31, 32, 33, 63, 64, 65, 100, 127, 128, 129, 257,
        65537,
    ] {
        for offset in [0, 1, 2, 3] {
            check_bgra2mask(width, false, offset);
            check_bgra2mask(width, true, offset);
        }
    }
}

#[test]
fn scanline_compositor_simd_test_bgra2mask_all_source_and_clip_alpha_combinations() {
    // A zero destination exposes the clipped alpha. Nonzero destination
    // boundaries also check both successive divisions and their largest
    // products.
    const WIDTH: usize = 256 * 256;
    let mut src = vec![[0u8; 4]; WIDTH];
    let mut clip = vec![0u8; WIDTH];
    for i in 0..WIDTH {
        src[i] = bgra(1, 2, 3, (i / 256) as u8);
        clip[i] = (i % 256) as u8;
    }
    for back in [0u8, 1, 127, 128, 254, 255] {
        let mut dest = vec![back; WIDTH];
        let expected: Vec<u8> = src
            .iter()
            .zip(&clip)
            .map(|(input, &cover)| {
                let alpha = u32::from(input[3]) * u32::from(cover) / 255;
                let back = u32::from(back);
                (back + alpha - back * alpha / 255) as u8
            })
            .collect();
        rows::composite_row_bgra2mask(&src, Some(&clip), &mut dest);
        assert_eq!(dest, expected, "destination alpha={back}");
    }
}

#[test]
fn scanline_compositor_simd_test_bgra2mask_all_source_and_dest_alpha_combinations() {
    // Without clipping, cover every source/destination alpha pair and the
    // rounding boundaries of the alpha union's division by 255.
    const WIDTH: usize = 256 * 256;
    let mut src = vec![[0u8; 4]; WIDTH];
    let mut dest = vec![0u8; WIDTH];
    let mut expected = vec![0u8; WIDTH];
    for i in 0..WIDTH {
        let alpha = (i / 256) as u32;
        let back = (i % 256) as u32;
        src[i] = bgra(1, 2, 3, alpha as u8);
        dest[i] = back as u8;
        expected[i] = (back + alpha - back * alpha / 255) as u8;
    }
    rows::composite_row_bgra2mask(&src, None, &mut dest);
    assert_eq!(dest, expected);
}

#[test]
fn scanline_compositor_simd_test_bgra2mask_constant_alpha_and_tails() {
    // Exercise the same extreme inputs in full vectors and scalar tails.
    const ALPHA: [u8; 6] = [0, 1, 127, 128, 254, 255];
    for width in [1usize, 3, 7, 8, 9, 15, 16, 17, 31, 32, 33, 65] {
        let mut src = vec![[0u8; 4]; width];
        let mut clip = vec![0u8; width];
        let mut dest = vec![0u8; width];
        for a in ALPHA {
            for c in ALPHA {
                for back in ALPHA {
                    for i in 0..width {
                        src[i][3] = a;
                        clip[i] = c;
                        dest[i] = back;
                    }
                    let alpha = u32::from(a) * u32::from(c) / 255;
                    let expected = (u32::from(back) + alpha - u32::from(back) * alpha / 255) as u8;
                    rows::composite_row_bgra2mask(&src, Some(&clip), &mut dest);
                    for &value in &dest {
                        assert_eq!(value, expected, "width={width}");
                    }
                }
            }
        }
    }
}

// BGR24 -> BGRx expand via public path. RGB copied verbatim; padding byte
// 0xFF under libyuv, untouched by scalar (kBgrx padding, not displayed).
// The port is the scalar row.
#[test]
fn scanline_compositor_simd_test_composite_rgb_bitmap_line_bgr24_to_bgrx() {
    const WIDTH: usize = 67; // non-multiple-of-16: exercises libyuv tail

    let src: Vec<u8> = (0..WIDTH * 3).map(|i| (i * 7 + 1) as u8).collect();
    const PAD: u8 = 0x3C; // sentinel: 0xFF-stamp vs left-as-is
    let mut dest = vec![PAD; WIDTH * 4];

    let mut compositor = ScanlineCompositor::new();
    assert!(compositor.init(
        DibFormat::Bgrx,
        DibFormat::Bgr,
        /*src_palette=*/ &[],
        /*mask_color=*/ 0,
        BlendMode::Normal,
        /*rgb_byte_order=*/ false,
    ));
    compositor.composite_rgb_bitmap_line(&mut dest, &src, WIDTH as i32, /*clip_scan=*/ None);

    for i in 0..WIDTH {
        assert_eq!(dest[i * 4], src[i * 3], "blue @ {i}");
        assert_eq!(dest[i * 4 + 1], src[i * 3 + 1], "green @ {i}");
        assert_eq!(dest[i * 4 + 2], src[i * 3 + 2], "red @ {i}");
        assert_eq!(dest[i * 4 + 3], PAD, "padding @ {i}"); // scalar leaves it
    }
}
