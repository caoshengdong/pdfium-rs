// Copyright 2026 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxge/cfx_font_unittest.cpp

use super::*;
use crate::font_util::{FONT_STYLE_SERIF, FONT_USE_EXTERN_ATTR};
use fxcrt::Rect;

fn load(name: &str) -> Font {
    let path = format!("{}/tests/resources/{name}", env!("CARGO_MANIFEST_DIR"));
    let bytes = std::fs::read(path).unwrap();
    let mut font = Font::new();
    assert!(font.load_face_zero_from_span(&bytes, false, 0));
    font
}

#[test]
fn get_char_codes_and_indices() {
    let font = load("fonts/Ahem.ttf");

    let results = font.get_char_codes_and_indices(0xffff);
    assert_eq!(278, results.len());
    let pair = |index: usize| (results[index].char_code, results[index].glyph_index);
    assert_eq!((32, 3), pair(0));
    assert_eq!((33, 4), pair(1));
    assert_eq!((65279, 245), pair(277));
}

#[test]
fn get_char_bbox() {
    let font = load("fonts/Ahem.ttf");

    assert_eq!(Some(Rect::new(0, 812, 1000, -199)), font.get_char_bbox(4));
    assert_eq!(
        Some(Rect::new(0, 0, 0, 0)),
        font.get_char_bbox(Face::INVALID_GLYPH_INDEX)
    );
}

#[test]
fn parse_gsub_table() {
    let font = load("fonts/bug_377948405.ttf");
    let gsub = font.parse_gsub_table().unwrap();
    assert_eq!(0, gsub.get_vertical_glyph(0));
    assert_eq!(0, gsub.get_vertical_glyph(1));

    let sc_font = load("NotoSansCJK/NotoSansSC-Regular.subset.otf");
    let sc_gsub = sc_font.parse_gsub_table().unwrap();
    assert_eq!(0, sc_gsub.get_vertical_glyph(0));
    assert_eq!(0, sc_gsub.get_vertical_glyph(1));
    assert_eq!(10, sc_gsub.get_vertical_glyph(2));
    assert_eq!(0, sc_gsub.get_vertical_glyph(3));
}

/// Not in the original.
#[test]
fn built_in_fonts_without_system_fonts() {
    let font_mgr = FontMgr::new();
    let load = |name: &str, flags: u32, weight: i32| {
        let mut font = Font::new();
        let name = ByteString::from(name);
        font.load_subst_face(
            &font_mgr,
            &name,
            false,
            flags,
            weight,
            0,
            CodePage::DefAnsi,
            false,
        );
        font
    };
    let courier = load("Courier", 0, 0);
    assert_eq!("ChromFixed", &courier.get_ps_name().to_string()[..10]);
    assert!(!courier.get_subst_font().unwrap().is_built_in_generic_font());
    let bold = load("Arial,Bold", 0, 0);
    assert!(bold.get_ps_name().contains("Bold"));

    // Fonts nobody knows get one of the two that can be adjusted.
    let sans = load("NoSuchFont", FONT_USE_EXTERN_ATTR, 700);
    let subst_font = sans.get_subst_font().unwrap();
    assert!(subst_font.is_built_in_generic_font());
    assert_eq!("Chrome Sans", *subst_font.get_family());
    assert_eq!(700, subst_font.get_weight());
    let serif = load("NoSuchFont", FONT_STYLE_SERIF, 0);
    assert_eq!(
        "Chrome Serif",
        *serif.get_subst_font().unwrap().get_family()
    );

    // The same built-in font is opened once, and its glyphs are kept once.
    let again = load("Courier", 0, 0);
    let (face, again_face) = (courier.get_face().unwrap(), again.get_face().unwrap());
    assert!(std::rc::Rc::ptr_eq(face, again_face));
    let gid = courier.get_char_index(65);
    let matrix = fxcrt::Matrix::new(12.0, 0.0, 0.0, 12.0, 0.0, 0.0);
    let mode = crate::font_util::FontAntiAliasingMode::Normal;
    let glyph = courier
        .load_glyph_bitmap(gid, false, &matrix, 0, mode)
        .unwrap();
    let same = again
        .load_glyph_bitmap(gid, false, &matrix, 0, mode)
        .unwrap();
    assert!(std::rc::Rc::ptr_eq(&glyph, &same));
}
