// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

// PDFium has no unit test for this file. The forms here stand for those of
// the page layer.

use std::any::Any;
use std::rc::Weak;

use fxge::FontMgr;
use fxge::dib::dibitmap::DIBitmap;
use fxge::dib::fx_dib::DibFormat;
use parser::{Array, Document, Name, Number, Reference, Stream};

use super::*;
use crate::{Font, FormIface};

type FontSlot = RefCell<Weak<Font>>;

/// A form whose stream is `<width> [d1 <four numbers>] [image|empty]` or
/// `use <code>`, which shows a glyph of the same font.
struct TestForm {
    text: String,
    font: Rc<FontSlot>,
    resources: Option<Rc<Dictionary>>,
}

impl TestForm {
    fn numbers(&self) -> Vec<f32> {
        self.text
            .split(' ')
            .filter_map(|word| word.parse().ok())
            .collect()
    }
}

impl FormIface for TestForm {
    fn parse_content_for_type3_char(&mut self, type3_char: &Rc<Type3Char>) {
        let numbers = self.numbers();
        if self.text.starts_with("use") {
            let font = self.font.borrow().upgrade().unwrap();
            let used = font.as_type3_font().unwrap().load_char(numbers[0] as u32);
            let width = used.map_or(-1.0, |used| used.width() as f32);
            type3_char.initialize_from_stream_data(true, &[width, 0.0, 0.0, 0.0, 0.0, 0.0]);
            return;
        }
        let mut data = [0.0; 6];
        data[0] = numbers[0];
        for (value, number) in data[2..].iter_mut().zip(&numbers[1..]) {
            *value = *number;
        }
        type3_char.initialize_from_stream_data(numbers.len() == 1, &data);
    }

    fn has_page_objects(&self) -> bool {
        !self.text.contains("empty")
    }

    fn calc_bounding_box(&self) -> FloatRect {
        FloatRect::new(1.0, 2.0, 3.0, 4.0)
    }

    fn get_bitmap_and_matrix_from_sole_image_of_form(&self) -> Option<(Rc<DIBitmap>, Matrix)> {
        let bitmap = DIBitmap::with_size(1, 1, DibFormat::Mask1bpp)?;
        self.text
            .contains("image")
            .then(|| (Rc::new(bitmap), Matrix::new(2.0, 0.0, 0.0, 2.0, 0.0, 0.0)))
    }
}

struct TestFactory(Rc<FontSlot>);

impl FormFactoryIface for TestFactory {
    fn create_form(
        &self,
        _document: &Rc<Document>,
        page_resources: Option<Rc<Dictionary>>,
        form_stream: Rc<Stream>,
    ) -> Box<dyn FormIface> {
        Box::new(TestForm {
            text: form_stream.get_unicode_text(),
            font: Rc::clone(&self.0),
            resources: page_resources,
        })
    }
}

/// A font with a procedure for each of the codes from 65 on. The document
/// has to be kept.
fn make_font(procs: &[&str], change: impl FnOnce(&Dictionary)) -> (Rc<Document>, Rc<Font>) {
    let doc = Document::new(None, None);
    let font_dict = Dictionary::new();
    font_dict.set_for("Subtype", Name::new("Type3"));
    let matrix = Array::new();
    for value in [0.01, 0.0, 0.0, 0.01, 0.0, 0.0] {
        matrix.append(Number::new_float(value));
    }
    font_dict.set_for("FontMatrix", matrix);
    let char_procs = Dictionary::new();
    let differences = Array::new();
    differences.append(Number::new_int(65));
    for (i, text) in procs.iter().enumerate() {
        let name = format!("g{i}");
        let stream = Stream::from_data(text.as_bytes().to_vec(), Dictionary::new());
        let number = doc.add_indirect_object(stream);
        char_procs.set_for(&name, Reference::new(Some(doc.holder()), number));
        differences.append(Name::new(name.as_str()));
    }
    font_dict.set_for("CharProcs", char_procs);
    let encoding = Dictionary::new();
    encoding.set_for("Differences", differences);
    font_dict.set_for("Encoding", encoding);
    change(&font_dict);

    let slot = Rc::new(FontSlot::default());
    let factory = Rc::new(TestFactory(Rc::clone(&slot)));
    let font = Font::create(
        Some(&doc),
        font_dict,
        &Rc::new(FontMgr::new()),
        Some(factory),
    )
    .unwrap();
    *slot.borrow_mut() = Rc::downgrade(&font);
    (doc, font)
}

#[test]
fn chars() {
    let (_doc, font) = make_font(
        &["5", "6 d1 1 2 3 4 image", "7 d1 1 2 3 4", "8 empty"],
        |_| {},
    );
    assert!(font.is_type3_font() && font.is_embedded());
    assert_eq!(font.glyph_from_char_code(65), Face::INVALID_GLYPH_INDEX);
    let type3_font = font.as_type3_font().unwrap();
    assert_eq!(type3_font.get_font_matrix().a, 0.01);

    // Without a box of its own, the glyph has that of its content.
    let a = type3_font.load_char(65).unwrap();
    assert!(a.colored());
    assert_eq!(a.width(), 50);
    assert_eq!(a.bbox(), Rect::new(10, 40, 30, 20));
    assert!(!a.load_bitmap_from_sole_image_of_form());
    assert!(a.get_bitmap().is_none());
    assert!(Rc::ptr_eq(&a, &type3_font.load_char(65).unwrap()));
    // The page layer gets its own type back.
    let form: Rc<dyn Any> = a.form().unwrap();
    assert_eq!(form.downcast::<TestForm>().unwrap().text, "5");

    let b = type3_font.load_char(66).unwrap();
    assert!(!b.colored());
    assert!(b.form().is_some());
    assert!(b.load_bitmap_from_sole_image_of_form());
    assert!(b.form().is_none());
    assert!(b.get_bitmap().is_some());
    assert_eq!(b.matrix().a, 2.0);
    assert!(b.load_bitmap_from_sole_image_of_form());

    let c = type3_font.load_char(67).unwrap();
    assert!(!c.load_bitmap_from_sole_image_of_form());
    assert!(c.form().is_some());

    let d = type3_font.load_char(68).unwrap();
    assert!(d.form().is_none());
    assert_eq!(d.width(), 80);

    assert!(type3_font.load_char(69).is_none());
    assert!(type3_font.load_char(1000).is_none());
    assert_eq!(font.get_char_width(66), 60);
    assert_eq!(font.get_char_width(69), 0);
    assert_eq!(font.get_char_bbox(69), Rect::default());

    font.will_be_destroyed();
    assert!(c.form().is_none());
}

#[test]
fn metrics() {
    let (_doc, font) = make_font(&["5", "7 d1 1 2 6 5"], |font_dict| {
        let widths = Array::new();
        for width in [12.5, 0.0, 3.0] {
            widths.append(Number::new_float(width));
        }
        font_dict.set_for("Widths", widths);
        font_dict.set_for("FirstChar", Number::new_int(65));
    });
    assert_eq!(font.get_char_width(65), 125);
    // Zero counts as no width.
    assert_eq!(font.get_char_width(66), 70);
    assert_eq!(font.get_char_width(67), 30);
    assert_eq!(font.get_char_width(68), 0);

    assert_eq!(font.get_font_bbox(), Rect::default());
    font.as_type3_font().unwrap().check_type3_font_metrics();
    assert_eq!(font.get_font_bbox(), Rect::new(10, 50, 60, 20));
    assert_eq!(font.get_type_ascent(), 40);
    assert_eq!(font.get_type_descent(), 20);

    let (_doc, font) = make_font(&[], |font_dict| {
        let bbox = Array::new();
        for value in [-1, -2, 30, 40] {
            bbox.append(Number::new_int(value));
        }
        font_dict.set_for("FontBBox", bbox);
    });
    font.as_type3_font().unwrap().check_type3_font_metrics();
    assert_eq!(font.get_font_bbox().right, 299);
    assert_eq!(font.get_type_ascent(), font.get_font_bbox().top);
    assert_eq!(font.get_type_descent(), font.get_font_bbox().bottom);
}

#[test]
fn resources() {
    let resources_of = |font: &Font| {
        let type3_char = font.as_type3_font().unwrap().load_char(65).unwrap();
        let form: Rc<dyn Any> = type3_char.form().unwrap();
        form.downcast::<TestForm>().unwrap().resources.clone()
    };
    let page_resources = Dictionary::new();
    let (_doc, font) = make_font(&["5"], |_| {});
    font.as_type3_font()
        .unwrap()
        .set_page_resources(Some(Rc::clone(&page_resources)));
    assert!(Rc::ptr_eq(&resources_of(&font).unwrap(), &page_resources));

    let own_resources = Dictionary::new();
    let (_doc, font) = make_font(&["5"], |font_dict| {
        font_dict.set_for("Resources", Rc::clone(&own_resources));
    });
    font.as_type3_font()
        .unwrap()
        .set_page_resources(Some(page_resources));
    assert!(Rc::ptr_eq(&resources_of(&font).unwrap(), &own_resources));
}

#[test]
fn recursion() {
    // A glyph that uses itself, and a chain that is longer than allowed.
    let (_doc, font) = make_font(
        &["use 65", "use 67", "use 68", "use 69", "use 70", "9"],
        |_| {},
    );
    let type3_font = font.as_type3_font().unwrap();
    assert!(type3_font.load_char(65).is_some());
    assert_eq!(type3_font.char_loading_depth.get(), 0);
    assert!(type3_font.load_char(66).is_some());
    assert_eq!(font.get_char_width(70), 90);
}

#[test]
fn without_document_or_factory() {
    let (doc, font) = make_font(&["5"], |_| {});
    let font_dict = Rc::clone(font.get_font_dict());
    let type3_font = font.as_type3_font().unwrap();
    let no_factory = Font::create(Some(&doc), font_dict, &Rc::new(FontMgr::new()), None).unwrap();
    assert!(no_factory.as_type3_font().unwrap().load_char(65).is_none());
    drop(doc);
    assert!(type3_font.load_char(65).is_none());
    assert_eq!(font.get_char_width(65), 0);
}
