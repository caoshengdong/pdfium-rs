// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxcodec/jpx/jpx_unittest.cpp

//! The tests of the callbacks that read from memory (`DecodeData…`) are with the reader that
//! replaces them, in the `cio` module of the `openjpeg` crate.

use super::*;

const J2K_1BIT_10X2: &[u8] = include_bytes!("../../tests/resources/jpx/jpx_1bit_10x2.j2k");
const J2K_1BIT_SIGNED_8X2: &[u8] =
    include_bytes!("../../tests/resources/jpx/jpx_1bit_signed_8x2.j2k");
const J2K_1BIT_RGB_2X2: &[u8] = include_bytes!("../../tests/resources/jpx/jpx_1bit_rgb_2x2.j2k");
const GRAY_JP2: &[u8] = include_bytes!("../../tests/resources/jpx/gray.jp2");

fn component(dx: u32, dy: u32, w: u32, h: u32, value: i32) -> ImageComponent {
    let data = Some(vec![value; w as usize * h as usize]);
    ImageComponent {
        dx,
        dy,
        w,
        h,
        prec: 8,
        data,
        ..ImageComponent::default()
    }
}

fn sycc_image(comps: Vec<ImageComponent>) -> Image {
    Image {
        x1: comps[0].w,
        y1: comps[0].h,
        color_space: openjpeg::ColorSpace::Sycc,
        comps,
        ..Image::default()
    }
}

fn create(data: &[u8]) -> Decoder {
    Decoder::create(data, ColorSpaceOption::None, 0, true).unwrap()
}

/// What `memset` with 1 makes of an `int`.
const ONES: i32 = 0x0101_0101;

#[test]
fn yuv420_to_rgb() {
    // The original has a size of UINT_MAX too, whose samples do not fit any memory.
    for (w, expected) in [
        (0, false),
        (1, false),
        (30, false),
        (31, true),
        (32, true),
        (33, false),
        (34, false),
    ] {
        let y = component(1, 1, w, w, ONES);
        let chroma = component(1, 1, 16, 16, 0);
        let mut img = sycc_image(vec![y, chroma.clone(), chroma]);
        sycc420_to_rgb(&mut img);
        for i in 1..3 {
            assert_eq!(img.comps[0].w == img.comps[i].w, expected, "{w}");
            assert_eq!(img.comps[0].h == img.comps[i].h, expected, "{w}");
        }
    }
    let mut comps = vec![component(1, 1, 0, 0, 0), component(1, 1, 16, 16, 0)];
    comps.push(comps[1].clone());
    comps[0].w = u32::MAX;
    comps[0].h = u32::MAX;
    assert!(!sycc420_size_is_valid(&comps));
}

#[test]
fn yuv422_to_rgb() {
    let y = component(1, 1, 32, 16, ONES);
    let chroma = component(2, 1, 16, 16, 0);
    let mut img = sycc_image(vec![y, chroma.clone(), chroma]);
    sycc422_to_rgb(&mut img);
    assert!(img.comps.iter().all(|comp| (comp.w, comp.h) == (32, 16)));
}

#[test]
fn yuv444_to_rgb() {
    let y = component(1, 1, 16, 16, ONES);
    let chroma = component(1, 1, 16, 16, 0);
    let mut img = sycc_image(vec![y, chroma.clone(), chroma]);
    sycc444_to_rgb(&mut img);
    assert!(img.comps.iter().all(|comp| (comp.w, comp.h) == (16, 16)));
}

#[test]
fn color_sycc_to_rgb_sets_the_color_space() {
    let mut img = sycc_image(vec![ImageComponent::default(); 2]);
    color_sycc_to_rgb(&mut img);
    assert_eq!(img.color_space, openjpeg::ColorSpace::Gray);

    let y = component(1, 1, 16, 16, ONES);
    let chroma = component(1, 1, 16, 16, 0);
    let mut img = sycc_image(vec![y, chroma.clone(), chroma]);
    color_sycc_to_rgb(&mut img);
    assert_eq!(img.color_space, openjpeg::ColorSpace::Srgb);
}

#[test]
fn decode_1bpp_unsigned() {
    let mut decoder = create(J2K_1BIT_10X2);
    const PITCH: u32 = 4;
    let mut dest = [0xa5; 8];
    // Before start_decode().
    assert!(!decoder.can_decode_1bpp());
    assert!(!decoder.decode_1bpp(&mut dest, PITCH));

    assert!(decoder.start_decode());
    assert!(decoder.can_decode_1bpp());
    let info = decoder.get_info();
    assert_eq!((info.width, info.height, info.channels), (10, 2, 1));
    assert_eq!(decoder.get_component_size_for_testing(0), Some((10, 2)));

    // Pitch or buffer too small.
    assert!(!decoder.decode_1bpp(&mut dest, PITCH - 1));
    assert!(!decoder.decode_1bpp(&mut dest[..7], PITCH));

    assert!(decoder.decode_1bpp(&mut dest, PITCH));
    assert_eq!(dest, [0xac, 0x80, 0x00, 0x00, 0x53, 0x40, 0x00, 0x00]);

    // Larger pitch and trailing bytes past `height * pitch`.
    let mut wide_dest = [0xa5; 18];
    assert!(decoder.decode_1bpp(&mut wide_dest, 8));
    assert_eq!(
        wide_dest,
        [
            0xac, 0x80, 0, 0, 0, 0, 0, 0, 0x53, 0x40, 0, 0, 0, 0, 0, 0, 0xa5, 0xa5
        ]
    );
}

#[test]
fn decode_1bpp_signed() {
    let mut decoder = create(J2K_1BIT_SIGNED_8X2);
    assert!(decoder.start_decode());
    assert!(decoder.can_decode_1bpp());
    let mut dest = [0xa5; 8];
    assert!(decoder.decode_1bpp(&mut dest, 4));
    assert_eq!(dest, [0x6b, 0x00, 0x00, 0x00, 0x94, 0x00, 0x00, 0x00]);
}

#[test]
fn decode_1bpp_rejects_non_1_bit_or_multi_channel() {
    let mut dest = [0; 16];
    for (data, channels) in [(GRAY_JP2, 1), (J2K_1BIT_RGB_2X2, 3)] {
        let mut decoder = create(data);
        assert!(decoder.start_decode());
        assert_eq!(decoder.get_info().channels, channels);
        assert!(!decoder.can_decode_1bpp());
        assert!(!decoder.decode_1bpp(&mut dest, 4));
    }
}

#[test]
fn decode_1bpp_after_failed_start_decode() {
    // Truncate after main header.
    let mut decoder = create(&J2K_1BIT_10X2[..118]);
    assert!(!decoder.start_decode());
    assert!(!decoder.can_decode_1bpp());
    assert!(!decoder.decode_1bpp(&mut [0; 8], 4));
    // Not in the original: these are not to be called in the C++.
    assert!(!decoder.start_decode());
    assert_eq!(decoder.get_info(), JpxImageInfo::default());
    assert!(!decoder.decode(&mut [0; 8], 4, false, 1));
}

// Not in the original.
#[test]
fn rejects_what_is_no_image() {
    let jp2 = [0, 0, 0, 12, 0x6a, 0x50, 0x20, 0x20, 0x0d, 0x0a, 0x87, 0x0a];
    assert!(Decoder::create(&jp2, ColorSpaceOption::Normal, 0, false).is_none());
    assert!(Decoder::create(&[], ColorSpaceOption::None, 0, true).is_none());
    assert!(Decoder::create(GRAY_JP2, ColorSpaceOption::None, 33, true).is_none());
}

// Not in the original.
#[test]
fn decode_checks_its_arguments() {
    let mut decoder = create(J2K_1BIT_RGB_2X2);
    assert!(decoder.start_decode());
    let mut dest = [0; 16];
    assert!(decoder.decode(&mut dest, 8, false, 3));
    let rgb = dest;
    assert!(decoder.decode(&mut dest, 8, true, 3));
    assert_eq!([dest[2], dest[1], dest[0]], rgb[..3]);
    assert!(!decoder.decode(&mut dest, 8, false, 4));
    assert!(!decoder.decode(&mut dest, 4, false, 3));
    assert!(!decoder.decode(&mut dest[..15], 8, false, 3));
    assert!(!decoder.decode(&mut dest, 8, true, 1));
}
