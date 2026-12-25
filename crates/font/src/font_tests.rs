// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

// PDFium has no unit test for this file.

use parser::{Array, Name, Number, Reference};

use super::*;

fn create(doc: Option<&Rc<Document>>, font_dict: &Rc<Dictionary>) -> Rc<Font> {
    Font::create(doc, Rc::clone(font_dict), &Rc::new(FontMgr::new()), None).unwrap()
}

fn simple_font_dict(subtype: &str, name: &str) -> Rc<Dictionary> {
    let font_dict = Dictionary::new();
    font_dict.set_for("Subtype", Name::new(subtype));
    font_dict.set_for("BaseFont", Name::new(name));
    font_dict
}

fn set_numbers(dict: &Dictionary, key: &str, numbers: &[i32]) {
    let array = Array::new();
    for &number in numbers {
        array.append(Number::new_int(number));
    }
    dict.set_for(key, array);
}

#[test]
fn strings() {
    let font = create(None, &simple_font_dict("Type1", "Helvetica"));
    let mut offset = 0;
    assert_eq!(font.get_next_char(b"", &mut offset), 0);
    assert_eq!(font.get_next_char(b"ab", &mut offset), 97);
    assert_eq!(font.get_next_char(b"ab", &mut offset), 98);
    assert_eq!(font.get_next_char(b"ab", &mut offset), 98);
    assert_eq!(offset, 2);
    assert_eq!(font.count_char(b"ab"), 2);
    let mut str = ByteString::new();
    font.append_char(&mut str, 0x141);
    assert_eq!(str, "A");
    assert_eq!(font.get_string_width(b"AA"), 2 * 667);
    assert!(!font.is_vert_writing());
}

#[test]
fn standard_font_by_other_name() {
    let font = create(None, &simple_font_dict("Type1", "ArialMT"));
    assert!(font.is_type1_font() && font.is_standard_font());
    assert_eq!(*font.get_base_font_name(), "Helvetica");
    assert_eq!(font.get_font_flags(), FONT_STYLE_NON_SYMBOLIC);
    assert_eq!(font.get_font_weight(), Some(0));
    assert_eq!(font.get_subst_font_charset(), Some(Charset::Ansi));
    // An unknown type is a Type 1 font.
    assert!(create(None, &Dictionary::new()).is_type1_font());
}

#[test]
fn courier_widths() {
    // The widths of Courier are known before the font is looked for.
    let font = create(None, &simple_font_dict("Type1", "Courier"));
    assert_eq!(font.get_char_width(1), 600);
    assert!(!font.has_font_widths());
}

#[test]
fn widths() {
    let font_dict = simple_font_dict("TrueType", "Foo");
    set_numbers(&font_dict, "Widths", &[100, -1, 70000, 400]);
    font_dict.set_for("FirstChar", Number::new_int(65));
    font_dict.set_for("LastChar", Number::new_int(67));
    let font_desc = Dictionary::new();
    font_desc.set_for("MissingWidth", Number::new_int(50));
    font_dict.set_for("FontDescriptor", font_desc);
    let font = create(None, &font_dict);
    assert!(font.has_font_widths());
    // 0xffff stands for a width that is not known, and becomes 0.
    let widths: Vec<i32> = (64..70).map(|code| font.get_char_width(code)).collect();
    assert_eq!(widths, [50, 100, 0, 4464, 50, 50]);
    // Codes that are too large are taken for 0.
    assert_eq!(font.get_char_width(65 + 256), 50);

    // Out of order.
    font_dict.set_for("LastChar", Number::new_int(2));
    let font = create(None, &font_dict);
    assert_eq!(font.get_char_width(65), 50);
    font_dict.set_for("FirstChar", Number::new_int(254));
    font_dict.set_for("LastChar", Number::new_int(-1));
    let font = create(None, &font_dict);
    assert_eq!(font.get_char_width(254), 100);
    font_dict.set_for("FirstChar", Number::new_int(-1));
    let font = create(None, &font_dict);
    assert_eq!(font.get_char_width(254), 50);
}

#[test]
fn font_descriptor() {
    let font_dict = simple_font_dict("TrueType", "Foo");
    let font_desc = Dictionary::new();
    for (key, value) in [
        ("Flags", 4),
        ("ItalicAngle", -12),
        ("StemV", 150),
        ("Ascent", 900),
        ("Descent", 200),
        ("CapHeight", 700),
    ] {
        font_desc.set_for(key, Number::new_int(value));
    }
    set_numbers(&font_desc, "FontBBox", &[1, 2, 3, 4]);
    font_dict.set_for("FontDescriptor", Rc::clone(&font_desc));
    let font = create(None, &font_dict);
    assert_eq!(
        font.get_font_flags(),
        4 | FONT_STYLE_ITALIC | FONT_USE_EXTERN_ATTR
    );
    assert_eq!(font.get_italic_angle(), -12);
    assert_eq!(font.get_font_weight(), Some(740));
    assert_eq!(font.get_type_ascent(), 900);
    assert_eq!(font.get_type_descent(), -200);
    assert_eq!(font.get_font_bbox(), Rect::new(1, 4, 3, 2));

    font_desc.set_for("StemV", Number::new_int(i32::MAX));
    font_desc.set_for("Descent", Number::new_int(i32::MIN));
    let font = create(None, &font_dict);
    assert_eq!(font.get_font_weight(), None);
    font_desc.set_for("FontWeight", Number::new_int(333));
    let font = create(None, &font_dict);
    assert_eq!(font.get_font_weight(), Some(333));
}

#[test]
fn font_file_of_every_kind() {
    let doc = Document::new(None, None);
    let data = StandardFont::Times.get_font_data().to_vec();
    let font_file = doc.add_indirect_object(Stream::from_data(data, Dictionary::new()));
    for key in ["FontFile", "FontFile2", "FontFile3"] {
        let font_dict = simple_font_dict("Type1", "ABCDEF+Foo");
        let font_desc = Dictionary::new();
        font_desc.set_for(key, Reference::new(Some(doc.holder()), font_file));
        font_dict.set_for("FontDescriptor", font_desc);
        let font = create(Some(&doc), &font_dict);
        assert!(font.is_embedded(), "{key}");
        assert_eq!(*font.get_base_font_name(), "Foo");
        assert_eq!(font.get_char_width(b'A'.into()), 722);
        assert!(Rc::ptr_eq(&font.get_document().unwrap(), &doc));
        let glyph = font.glyph_from_char_code(b'A'.into());
        assert!(font.get_font().load_glyph_path(glyph, 0).is_some());
        assert!(font.get_char_bbox(b'A'.into()).top > 600);
    }
}

#[test]
fn differences() {
    let font_dict = simple_font_dict("Type1", "Helvetica");
    let encoding = Dictionary::new();
    encoding.set_for("BaseEncoding", Name::new("WinAnsiEncoding"));
    let differences = Array::new();
    differences.append(Name::new("Euro"));
    differences.append(Number::new_int(65));
    differences.append(Name::new("B"));
    differences.append(Name::new("alpha"));
    differences.append(Number::new_int(-1));
    differences.append(Name::new("C"));
    differences.append(Number::new_int(255));
    differences.append(Name::new("D"));
    differences.append(Name::new("E"));
    encoding.set_for("Differences", differences);
    font_dict.set_for("Encoding", encoding);
    let font = create(None, &font_dict);
    for (code, text) in [
        (0, "\u{20ac}"),
        (65, "B"),
        (66, "\u{3b1}"),
        (67, "C"),
        (255, "D"),
        (0x80, "\u{20ac}"),
    ] {
        assert_eq!(font.unicode_from_char_code(code), text, "{code}");
    }
    assert_eq!(font.char_code_from_unicode(0x42), Some(65));
    assert_eq!(font.char_code_from_unicode(0x4e00), None);
    assert!(font.is_unicode_compatible());
    let encoding = font.as_type1_font().unwrap().get_encoding();
    assert_eq!(encoding.unicode_from_char_code(65), 0x42);
    // The glyphs go with the names.
    let plain = create(None, &simple_font_dict("Type1", "Helvetica"));
    assert_eq!(
        font.glyph_from_char_code(65),
        plain.glyph_from_char_code(66)
    );
}

#[test]
fn fallback_font() {
    let font_dict = simple_font_dict("Type1", "Helvetica");
    let font = create(None, &font_dict);
    assert!(font.get_font_fallback(0).is_none());
    assert_eq!(
        font.fallback_glyph_from_charcode(0, 65),
        Face::INVALID_GLYPH_INDEX
    );
    // There is no code 1 in the encoding.
    assert_eq!(font.glyph_from_char_code(1), Face::INVALID_GLYPH_INDEX);
    let list = font.get_char_pos_list(&[1, 65], &[0.0, 7.0], 12.0);
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].fallback_font_position, 0);
    assert_eq!(list[0].glyph_index, Face::INVALID_GLYPH_INDEX);
    assert_eq!(list[0].unicode, 1);
    assert_eq!(list[1].fallback_font_position, -1);
    assert_eq!(list[1].origin, PointF::new(7.0, 0.0));
    assert_eq!(list[1].font_char_width, 667);
    assert!(!list[1].glyph_adjust && !list[1].is_cid_font);

    assert!(font.get_font_fallback(0).is_some());
    assert!(font.get_font_fallback(1).is_none());
    assert!(font.get_font_fallback(-1).is_none());
    assert_ne!(
        font.fallback_glyph_from_charcode(0, 65),
        Face::INVALID_GLYPH_INDEX
    );
}

#[test]
fn resource_name() {
    let font = create(None, &simple_font_dict("Type1", "Helvetica"));
    assert!(font.get_resource_name().is_empty());
    font.set_resource_name("F1".into());
    assert_eq!(font.get_resource_name(), "F1");
}
