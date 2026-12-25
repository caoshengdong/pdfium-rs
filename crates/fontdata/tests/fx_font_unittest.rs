// Copyright 2018 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxge/fx_font_unittest.cpp (FXFontTest.UnicodeFromAdobeName
// and FXFontTest.AdobeNameFromUnicode; the other tests of the file are not
// about glyph names)
//
// `UnicodeFromAdobeName` and `AdobeNameFromUnicode` of fx_font.cpp go through
// `CFX_Face`, which with FreeType calls the two functions of this crate and
// masks the variant bit off the first. The tests are kept here, on the
// functions that do the work.

use fontdata::{VARIANT_BIT, fxft_adobe_name_from_unicode, fxft_unicode_from_adobe_name};

/// `CFX_Face::UnicodeFromAdobeName`, the FreeType branch.
fn unicode_from_adobe_name_masked(name: &str) -> u32 {
    fxft_unicode_from_adobe_name(name) & !VARIANT_BIT
}

#[test]
fn unicode_from_adobe_name() {
    assert_eq!(0x0000, unicode_from_adobe_name_masked("nonesuch"));
    assert_eq!(0x0000, unicode_from_adobe_name_masked(""));
    assert_eq!(0x00b6, unicode_from_adobe_name_masked("paragraph"));
    assert_eq!(0x00d3, unicode_from_adobe_name_masked("Oacute"));
    assert_eq!(0x00fe, unicode_from_adobe_name_masked("thorn"));
    assert_eq!(0x0384, unicode_from_adobe_name_masked("tonos"));
    assert_eq!(0x2022, unicode_from_adobe_name_masked("bullet"));
}

#[test]
fn adobe_name_from_unicode() {
    assert_eq!("", fxft_adobe_name_from_unicode(0x0000));
    assert_eq!("divide", fxft_adobe_name_from_unicode(0x00f7));
    assert_eq!("Lslash", fxft_adobe_name_from_unicode(0x0141));
    assert_eq!("tonos", fxft_adobe_name_from_unicode(0x0384));
    assert_eq!("afii57513", fxft_adobe_name_from_unicode(0x0691));
    assert_eq!("angkhankhuthai", fxft_adobe_name_from_unicode(0x0e5a));
    assert_eq!("Euro", fxft_adobe_name_from_unicode(0x20ac));
}
