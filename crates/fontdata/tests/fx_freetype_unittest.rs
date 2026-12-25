// Copyright 2026 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxge/freetype/fx_freetype_unittest.cpp
// (FXFreeTypeTest.VersionSupportsHinting asks the FreeType library for its
// version and has nothing to test here)

use fontdata::{VARIANT_BIT, fxft_adobe_name_from_unicode, fxft_unicode_from_adobe_name};

#[test]
fn unicode_from_adobe_name() {
    // Empty or invalid names.
    assert_eq!(0, fxft_unicode_from_adobe_name(""));
    assert_eq!(0, fxft_unicode_from_adobe_name("not_a_valid_name"));
    assert_eq!(0, fxft_unicode_from_adobe_name(".notdef"));

    // uniXXXX format.
    assert_eq!(0x0041, fxft_unicode_from_adobe_name("uni0041"));
    assert_eq!(0x0020, fxft_unicode_from_adobe_name("uni0020"));
    assert_eq!(0xFFFF, fxft_unicode_from_adobe_name("uniFFFF"));
    // Invalid uni formats (non-hex, wrong length).
    assert_eq!(0, fxft_unicode_from_adobe_name("uni"));
    assert_eq!(0, fxft_unicode_from_adobe_name("uni004"));
    assert_eq!(0, fxft_unicode_from_adobe_name("uni004G"));
    assert_eq!(0, fxft_unicode_from_adobe_name("uni0041extra"));

    // uniXXXX with dot variant (bit 31 set).
    assert_eq!(VARIANT_BIT, 1 << 31);
    assert_eq!(
        0x0041 | VARIANT_BIT,
        fxft_unicode_from_adobe_name("uni0041.swash")
    );

    // uXXXX format (4 to 6 hex digits).
    assert_eq!(0x0041, fxft_unicode_from_adobe_name("u0041"));
    assert_eq!(0x1F600, fxft_unicode_from_adobe_name("u1F600"));
    assert_eq!(0x10FFFF, fxft_unicode_from_adobe_name("u10FFFF"));
    // Invalid u formats.
    assert_eq!(0, fxft_unicode_from_adobe_name("u1"));
    assert_eq!(0, fxft_unicode_from_adobe_name("u12"));
    assert_eq!(0, fxft_unicode_from_adobe_name("u123"));
    assert_eq!(0, fxft_unicode_from_adobe_name("u0041G"));

    // uXXXX with dot variant.
    assert_eq!(
        0x0041 | VARIANT_BIT,
        fxft_unicode_from_adobe_name("u0041.alt")
    );
    assert_eq!(
        0x1F600 | VARIANT_BIT,
        fxft_unicode_from_adobe_name("u1F600.variant")
    );

    // Standard Adobe glyph names.
    assert_eq!(0x0041, fxft_unicode_from_adobe_name("A"));
    assert_eq!(0x0020, fxft_unicode_from_adobe_name("space"));
    assert_eq!(0x0026, fxft_unicode_from_adobe_name("ampersand"));

    // Standard Adobe glyph names with dot variant.
    assert_eq!(
        0x0041 | VARIANT_BIT,
        fxft_unicode_from_adobe_name("A.swash")
    );
}

#[test]
fn adobe_name_from_unicode() {
    assert_eq!("A", fxft_adobe_name_from_unicode('A' as u32));
    assert_eq!("space", fxft_adobe_name_from_unicode(' ' as u32));
    assert_eq!("ampersand", fxft_adobe_name_from_unicode('&' as u32));

    // Non-existent unicode point.
    assert_eq!("", fxft_adobe_name_from_unicode(0xFFFF));
}
