// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fpdfapi/font/cpdf_cidfont_unittest.cpp

use fxge::FontMgr;
use parser::{Dictionary, Document, Name, Number, Reference, Stream};

use super::*;
use crate::Font;

/// The font of a Type 0 dictionary with this encoding and CIDFont.
fn make_font(encoding: impl Into<Object>, descendant_font: Rc<Dictionary>) -> Option<Rc<Font>> {
    let doc = Document::new(None, None);
    let font_dict = Dictionary::new();
    font_dict.set_for("Subtype", Name::new("Type0"));
    font_dict.set_for("Encoding", encoding);
    let descendant_fonts = Array::new();
    descendant_fonts.append(descendant_font);
    font_dict.set_for("DescendantFonts", descendant_fonts);
    Font::create(Some(&doc), font_dict, &Rc::new(FontMgr::new()), None)
}

fn numbers(numbers: &[i32]) -> Rc<Array> {
    let array = Array::new();
    for &number in numbers {
        array.append(Number::new_int(number));
    }
    array
}

#[test]
fn cid_font_test_bug_920636() {
    let descendant_font = Dictionary::new();
    descendant_font.set_for("BaseFont", Name::new("CourierStd"));
    let font = make_font(Name::new("Identity\u{2212}H"), descendant_font).unwrap();

    // It would be nice if we can test more values here. However, the glyph
    // indices are sometimes machine dependent.
    for (charcode, glyph) in [(0, 31), (256, 287), (34661, 34692)] {
        assert_eq!(font.glyph_from_char_code(charcode), glyph);
    }
}

// The tests below are not from PDFium.

#[test]
fn transform_table() {
    assert_eq!(JAPAN1_VERTICAL_CIDS.len(), 154);
    assert!(JAPAN1_VERTICAL_CIDS.is_sorted_by_key(|transform| transform.cid));
    assert_eq!(CidFont::cid_transform_to_float(0), 0.0);
    assert_eq!(CidFont::cid_transform_to_float(127), 1.0);
    assert_eq!(CidFont::cid_transform_to_float(128), -1.0);
    assert_eq!(CidFont::cid_transform_to_float(255), 0.0);
}

#[test]
fn widths() {
    let descendant_font = Dictionary::new();
    descendant_font.set_for("BaseFont", Name::new("Foo"));
    descendant_font.set_for("DW", Number::new_int(700));
    let widths = numbers(&[1]);
    widths.append(numbers(&[10, 20, 30]));
    for number in [
        10, 20, 300, 15, 16, 400, 2, 2, 999, 5, 4, 1, -5, 0, 77, 65536, 70000, 1,
    ] {
        widths.append(Number::new_int(number));
    }
    widths.append(Number::new_int(12));
    widths.append(numbers(&[500]));
    // An array where a number has to be ends the list.
    widths.append(numbers(&[1]));
    widths.append(Number::new_int(30));
    widths.append(numbers(&[600]));
    descendant_font.set_for("W", widths);
    let font = make_font(Name::new("Identity-H"), descendant_font).unwrap();
    assert!(!font.is_vert_writing());
    assert!(font.is_cid_font());
    for (cid, width) in [
        (0, 77),
        (1, 10),
        (2, 20),
        (3, 30),
        (4, 700),
        (10, 300),
        (12, 300),
        (15, 300),
        (20, 300),
        (21, 700),
        (30, 700),
    ] {
        assert_eq!(font.get_char_width(cid), width, "{cid}");
    }
    let cid_font = font.as_cid_font().unwrap();
    // The empty and unreachable ranges are not kept.
    assert_eq!(cid_font.width_list.len(), 7);
    assert_eq!(font.get_string_width(&[0, 1, 0, 2, 0, 99]), 10 + 20 + 700);
    assert_eq!(font.count_char(&[0, 1, 0, 2, 0]), 3);
    assert_eq!(cid_font.get_char_size(1), 2);
    let mut str = ByteString::new();
    font.append_char(&mut str, 0x1234);
    assert_eq!(str.as_bytes(), b"\x12\x34");
}

#[test]
fn vertical_metrics() {
    let descendant_font = Dictionary::new();
    descendant_font.set_for("BaseFont", Name::new("Foo"));
    descendant_font.set_for("Subtype", Name::new("CIDFontType0"));
    descendant_font.set_for("DW2", numbers(&[800, -900]));
    let w = numbers(&[7]);
    w.append(numbers(&[600]));
    descendant_font.set_for("W", w);
    let w2 = numbers(&[5]);
    w2.append(numbers(&[-1, 2, 3, -4, 5]));
    for number in [10, 11, -7, 8, 9, 20, 21, -5] {
        w2.append(Number::new_int(number));
    }
    descendant_font.set_for("W2", w2);
    let font = make_font(Name::new("Identity-V"), descendant_font).unwrap();
    assert!(font.is_vert_writing());
    let cid_font = font.as_cid_font().unwrap();
    for (cid, width, x, y) in [
        (0, -900, 500, 800),
        (5, -1, 2, 3),
        (6, -4, 5, 0),
        (7, -900, 300, 800),
        (10, -7, 8, 9),
        (11, -7, 8, 9),
        // The last range is cut off.
        (20, -900, 500, 800),
    ] {
        assert_eq!(cid_font.get_vert_width(cid), width, "{cid}");
        assert_eq!(cid_font.get_vert_origin(cid), Point16::new(x, y), "{cid}");
    }

    let list = font.get_char_pos_list(&[5, Font::INVALID_CHAR_CODE, 10], &[0.0, 1.0, 20.0], 10.0);
    assert_eq!(list.len(), 2);
    assert_eq!((list[0].origin.x, list[0].origin.y), (-0.02, -0.03));
    assert_eq!((list[1].origin.x, list[1].origin.y), (-0.08, 20.0 - 0.09));
    assert!(list[0].is_cid_font);
}

#[test]
fn repeated_metrics_are_not_kept() {
    let inner = numbers(&[1; 1000]);
    let widths = Array::new();
    for _ in 0..1000 {
        widths.append(Number::new_int(0));
        widths.append(Rc::clone(&inner));
    }
    assert_eq!(load_metrics_array::<1>(&widths).len(), 1000);
}

#[test]
fn damaged_dictionaries() {
    let doc = Document::new(None, None);
    let font_mgr = Rc::new(FontMgr::new());
    let create = |font_dict: &Rc<Dictionary>| {
        Font::create(Some(&doc), Rc::clone(font_dict), &font_mgr, None)
    };
    let font_dict = Dictionary::new();
    font_dict.set_for("Subtype", Name::new("Type0"));
    assert!(create(&font_dict).is_none());
    font_dict.set_for("DescendantFonts", Array::new());
    assert!(create(&font_dict).is_none());
    let descendant_fonts = Array::new();
    descendant_fonts.append(Dictionary::new());
    font_dict.set_for("DescendantFonts", Rc::clone(&descendant_fonts));
    assert!(create(&font_dict).is_none());
    font_dict.set_for("Encoding", Number::new_int(1));
    assert!(create(&font_dict).is_none());
    font_dict.set_for("Encoding", Name::new("Identity-H"));
    assert!(create(&font_dict).is_some());
    descendant_fonts.append(Dictionary::new());
    assert!(create(&font_dict).is_none());
}

#[test]
fn japanese_without_the_font() {
    let descendant_font = Dictionary::new();
    descendant_font.set_for("BaseFont", Name::new("Ryumin-Light"));
    descendant_font.set_for("Subtype", Name::new("CIDFontType0"));
    let font = make_font(Name::new("90ms-RKSJ-V"), descendant_font).unwrap();
    assert!(font.is_vert_writing());
    assert!(font.is_unicode_compatible());
    // One byte, then two.
    let mut offset = 0;
    let string = b"A\x82\xa0";
    assert_eq!(font.get_next_char(string, &mut offset), 0x41);
    assert_eq!(font.get_next_char(string, &mut offset), 0x82a0);
    assert_eq!(offset, 3);
    assert_eq!(font.unicode_from_char_code(0x82a0), "\u{3042}");
    assert_eq!(font.char_code_from_unicode(0x3042), Some(0x82a0));
    let cid_font = font.as_cid_font().unwrap();
    assert_eq!(cid_font.cid_from_char_code(0x82a0), 843);
    assert!(cid_font.get_cid_transform(843).is_none());
    // The prolonged sound mark, U+30FC, has a vertical form of its own.
    let cid = cid_font.cid_from_char_code(0x815b);
    let transform = cid_font.get_cid_transform(cid).unwrap();
    assert_eq!(transform.cid, 7891);
    let list = font.get_char_pos_list(&[0x815b], &[0.0], 1000.0);
    assert!(list[0].glyph_adjust);
    assert_eq!(list[0].adjust_matrix, [0.0, -126.0 / 127.0, 1.0, 0.0]);
}

#[test]
fn chinese_true_type_font() {
    let doc = Document::new(None, None);
    let font_mgr = Rc::new(FontMgr::new());
    let font_dict = Dictionary::new();
    font_dict.set_for("Subtype", Name::new("TrueType"));
    // SimSun in GBK.
    font_dict.set_for("BaseFont", Name::new(b"\xCB\xCE\xCC\xE5,Bold"));
    let font = Font::create(Some(&doc), Rc::clone(&font_dict), &font_mgr, None).unwrap();
    assert!(font.is_cid_font());
    assert_eq!(font.get_char_width(b'A'.into()), 500);
    assert_eq!(font.get_char_width(0x7f), 0);
    assert_eq!(font.get_char_width(0xd6d0), 1000);
    assert_eq!(font.unicode_from_char_code(0xd6d0), "\u{4e2d}");

    // With a font program it is an ordinary TrueType font.
    let font_desc = Dictionary::new();
    let font_file = doc.add_indirect_object(Stream::from_data(Vec::new(), Dictionary::new()));
    font_desc.set_for("FontFile2", Reference::new(Some(doc.holder()), font_file));
    font_dict.set_for("FontDescriptor", font_desc);
    let font = Font::create(Some(&doc), font_dict, &font_mgr, None).unwrap();
    assert!(font.is_true_type_font());
    assert!(!font.is_embedded());
}
