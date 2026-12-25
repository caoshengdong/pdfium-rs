// Copyright 2026 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fpdfapi/page/cpdf_dib_unittest.cpp

//! The tests of `cpdf_dib_unittest.cpp`, and some of this crate's own. Most
//! of what an image can be is compared with PDFium in `tests/images.rs`.

use std::rc::Rc;

use fxcrt::Size;
use fxge::dib::{DIBBase, DibFormat};
use parser::{Boolean, Document, Object, Stream};

use super::{Dib, DibError};
use crate::colorspace::Family;
use crate::test_support::{int, name, nums, stream, stream_ref, test_document};

fn load(doc: &Rc<Document>, stream: Rc<Stream>) -> Result<Dib, DibError> {
    let mut dib = Dib::new(Rc::downgrade(doc), stream);
    dib.load().map(|()| dib)
}

fn image_entries(width: i32, height: i32) -> Vec<(&'static str, Object)> {
    vec![
        ("Type", name("XObject")),
        ("Subtype", name("Image")),
        ("Width", int(width)),
        ("Height", int(height)),
    ]
}

/// `LoadDeviceRgbImage`: an uncompressed 2x1 DeviceRGB image.
fn load_device_rgb_image(bits_per_component: i32, data: &[u8]) -> Dib {
    let mut entries = image_entries(2, 1);
    entries.push(("BitsPerComponent", int(bits_per_component)));
    entries.push(("ColorSpace", name("DeviceRGB")));
    let doc = test_document();
    load(&doc, stream(data, entries)).unwrap()
}

/// `LoadJpxImageMask`
fn load_jpx_image_mask(
    (width, height): (i32, i32),
    data: &[u8],
    bits_per_component: Option<i32>,
    color_space: Option<&str>,
    invert_decode: bool,
) -> Result<Dib, DibError> {
    let mut entries = image_entries(width, height);
    entries.push(("ImageMask", Boolean::new(true).into()));
    entries.push(("Filter", name("JPXDecode")));
    if let Some(bits) = bits_per_component {
        entries.push(("BitsPerComponent", int(bits)));
    }
    if let Some(color_space) = color_space {
        entries.push(("ColorSpace", name(color_space)));
    }
    if invert_decode {
        entries.push(("Decode", nums(&[1.0, 0.0])));
    }
    let doc = test_document();
    load(&doc, stream(data, entries))
}

const MASK_DATA: &[u8] = include_bytes!("../../tests/resources/jpx_1bit_10x2.j2k");

/// Fewer than 8 bits per component: each component is read out of the bit
/// stream and scaled to 8 bits.
#[test]
fn default_decode_4_bits_per_component() {
    // Two pixels of 3 components at 4 bits each: R=0x0 G=0x8 B=0xf, then
    // R=0xf G=0x0 B=0x8.
    let dib = load_device_rgb_image(4, &[0x08, 0xff, 0x08]);
    // Each 4-bit sample scaled by 255 / 15, stored blue, green, red.
    assert_eq!(
        dib.get_scanline(0)[..6],
        [0xff, 0x88, 0x00, 0x88, 0x00, 0xff]
    );
}

/// 8 bits per component is a plain RGB-to-BGR swap.
#[test]
fn default_decode_8_bits_per_component() {
    let dib = load_device_rgb_image(8, &[0x11, 0x22, 0x33, 0x44, 0x55, 0x66]);
    assert_eq!(
        dib.get_scanline(0)[..6],
        [0x33, 0x22, 0x11, 0x66, 0x55, 0x44]
    );
}

/// 16 bits per component keeps the high byte of each big-endian sample.
#[test]
fn default_decode_16_bits_per_component() {
    let dib = load_device_rgb_image(
        16,
        &[
            0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc,
        ],
    );
    assert_eq!(
        dib.get_scanline(0)[..6],
        [0x55, 0x33, 0x11, 0xbb, 0x99, 0x77]
    );
}

#[test]
fn jpx_image_mask_without_bits_per_component() {
    let dib = load_jpx_image_mask((10, 2), MASK_DATA, None, None, false).unwrap();
    assert_eq!(dib.format(), DibFormat::Mask1bpp);
    assert_eq!(dib.get_scanline(0)[..2], [0x53, 0x7f]);
    assert_eq!(dib.get_scanline(1)[..2], [0xac, 0xbf]);
}

#[test]
fn jpx_image_mask_ignores_color_space() {
    let dib = load_jpx_image_mask((10, 2), MASK_DATA, Some(1), Some("DeviceRGB"), true).unwrap();
    assert_eq!(dib.format(), DibFormat::Mask1bpp);
    assert!(dib.get_color_space().is_none());
    assert_eq!(dib.get_scanline(0)[..2], [0xac, 0x80]);
    assert_eq!(dib.get_scanline(1)[..2], [0x53, 0x40]);
}

/// Without a JPEG 2000 decoder these are refused for want of it; once there
/// is one, they must still be.
#[test]
fn jpx_image_mask_rejects_invalid_streams() {
    let gray_data = include_bytes!("../../tests/resources/gray.jp2");
    let rgb_data = include_bytes!("../../tests/resources/jpx_1bit_rgb_2x2.j2k");
    let rejected = |size, data: &[u8]| {
        let result = load_jpx_image_mask(size, data, Some(1), None, false);
        assert_eq!(result.err(), Some(DibError::Jpx));
    };
    rejected((4, 4), gray_data);
    rejected((2, 2), rgb_data);
    // Codestream dimensions smaller than dictionary /Width or /Height.
    rejected((11, 2), MASK_DATA);
    rejected((10, 3), MASK_DATA);
}

/// The reasons that images are refused for.
#[test]
fn errors() {
    let doc = test_document();
    let refused = |size: (i32, i32), bits, color_space, filter: Option<&str>, data: &[u8]| {
        let mut entries = image_entries(size.0, size.1);
        entries.push(("BitsPerComponent", int(bits)));
        entries.push(("ColorSpace", name(color_space)));
        if let Some(filter) = filter {
            entries.push(("Filter", name(filter)));
        }
        load(&doc, stream(data, entries)).err()
    };
    let gray = "DeviceGray";
    assert_eq!(refused((1, 1), 8, gray, None, &[1]), None);
    assert_eq!(
        refused((0, 1), 8, gray, None, &[1]),
        Some(DibError::Dimension)
    );
    assert_eq!(
        refused((1, 131_073), 8, gray, None, &[1]),
        Some(DibError::Dimension)
    );
    assert_eq!(
        refused((1, 1), 3, gray, None, &[1]),
        Some(DibError::BitsPerComponent)
    );
    assert_eq!(
        refused((1, 1), 8, "Pattern", None, &[1]),
        Some(DibError::ColorSpace)
    );
    assert_eq!(refused((1, 1), 8, gray, None, &[]), Some(DibError::NoData));
    assert_eq!(
        refused((1, 1), 8, gray, Some("DCTDecode"), &[1, 2, 3]),
        Some(DibError::Decoder)
    );
}

/// The matte colour is that of the soft mask, in the colour space of the
/// image, with an alpha of 0; the mask can be taken once.
#[test]
fn soft_mask_with_matte() {
    let doc = test_document();
    let mut entries = image_entries(2, 2);
    entries.push(("BitsPerComponent", int(8)));
    entries.push(("ColorSpace", name("DeviceGray")));
    entries.push(("Matte", nums(&[1.0, 0.0, 0.5])));
    let mask = stream_ref(&doc, &[1, 2, 3, 4], entries);
    let mut entries = image_entries(1, 1);
    entries.push(("BitsPerComponent", int(8)));
    entries.push(("ColorSpace", name("DeviceRGB")));
    entries.push(("SMask", mask));

    let mut dib = Dib::new(Rc::downgrade(&doc), stream(&[9, 8, 7], entries));
    dib.load_dib_base(true, None, None, Family::Unknown, false, Size::new(0, 0))
        .unwrap();
    assert_eq!(dib.get_matte_color(), 0x00ff_0080);
    let mask = dib.detach_mask().unwrap();
    assert_eq!((mask.width(), mask.height()), (2, 2));
    assert_eq!(mask.get_scanline(1)[..2], [3, 4]);
    assert!(dib.detach_mask().is_none());
}

/// A line that is not there is zeros, if it has any length.
#[test]
fn lines_out_of_range() {
    let dib = load_device_rgb_image(8, &[0x11, 0x22, 0x33, 0x44, 0x55, 0x66]);
    for line in [-1, 1, i32::MIN, i32::MAX] {
        assert!(dib.get_scanline(line).iter().all(|byte| *byte == 0));
    }
}
