// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfdoc/cpdf_annotlist.cpp, cpdf_annotlist.h

//! The annotations of a page.
//!
//! PDFium makes the list from a `CPDF_Page`. The page crate does not exist
//! yet, so the list is made here from what it takes from the page: the
//! document, the dictionary of the page and the width of the page
//! (`CPDF_Page::GetPageWidth`), which places the popups.
//!
//! Left out is what draws: `DisplayAnnots` and `DisplayPass`. Their rule,
//! for the renderer that adds them: the annotations are drawn in the order
//! of the list, first those that are not widgets, then (if widgets are
//! shown) the widgets; an annotation is skipped if it is hidden
//! (`annotation_flags::HIDDEN`), if printing and it has not
//! `annotation_flags::PRINT`, or if not printing and it has
//! `annotation_flags::NO_VIEW`.
//!
//! Left out too is the making of appearance streams for the widgets of text
//! and choice fields of a form with /NeedAppearances
//! (`CPDF_GenerateAP::GenerateFormAP`, which needs fonts).

use std::rc::Rc;

use fxcrt::{ByteString, FloatRect};
use parser::decode::pdf_decode_text;
use parser::{Dictionary, Document, Name, Number, Object, PdfString};

use crate::annot::{Annot, AnnotSubtype};

/// `pdfium::form_flags::kButtonPushbutton`
const BUTTON_PUSHBUTTON: u32 = 1 << 16;

/// `PopupAppearsForAnnotType`
fn popup_appears_for_annot_type(subtype: AnnotSubtype) -> bool {
    match subtype {
        AnnotSubtype::Text
        | AnnotSubtype::Line
        | AnnotSubtype::Square
        | AnnotSubtype::Circle
        | AnnotSubtype::Polygon
        | AnnotSubtype::Polyline
        | AnnotSubtype::Highlight
        | AnnotSubtype::Underline
        | AnnotSubtype::Squiggly
        | AnnotSubtype::Strikeout
        | AnnotSubtype::Stamp
        | AnnotSubtype::Caret
        | AnnotSubtype::Ink
        | AnnotSubtype::FileAttachment
        | AnnotSubtype::Redact => true,
        AnnotSubtype::Unknown
        | AnnotSubtype::Link
        | AnnotSubtype::FreeText
        | AnnotSubtype::Popup
        | AnnotSubtype::Sound
        | AnnotSubtype::Movie
        | AnnotSubtype::Widget
        | AnnotSubtype::Screen
        | AnnotSubtype::PrinterMark
        | AnnotSubtype::TrapNet
        | AnnotSubtype::Watermark
        | AnnotSubtype::ThreeD
        | AnnotSubtype::RichMedia
        | AnnotSubtype::XfaWidget => false,
    }
}

/// `CreatePopupAnnot`
fn create_popup_annot(document: &Document, page_width: f32, annot: &Annot) -> Option<Rc<Annot>> {
    if !popup_appears_for_annot_type(annot.get_subtype()) {
        return None;
    }

    let parent_dict = annot.get_annot_dict();

    // TODO(crbug.com/40643646): Determine if we really need to check if
    // /Contents is empty or not. If so, optimize decoding for empty check.
    let contents = parent_dict.get_byte_string_for("Contents");
    if pdf_decode_text(contents.as_bytes()).is_empty() {
        return None;
    }

    let annot_dict = Dictionary::new();
    annot_dict.set_for("Type", Name::new("Annot"));
    annot_dict.set_for("Subtype", Name::new("Popup"));
    annot_dict.set_for("T", PdfString::new(parent_dict.get_byte_string_for("T")));
    annot_dict.set_for("Contents", PdfString::new(contents));

    let mut rect = parent_dict.get_rect_for("Rect");
    rect.normalize();
    let mut popup_rect = FloatRect::new(0.0, 0.0, 200.0, 200.0);
    // Note that if the popup can set its own dimensions, then we will need to
    // make sure that it isn't larger than the page size.
    if rect.left + popup_rect.width() > page_width && rect.bottom - popup_rect.height() < 0.0 {
        // If the annotation is on the bottom-right corner of the page, then
        // place the popup above and to the left of the annotation.
        popup_rect.translate(rect.right - popup_rect.width(), rect.top);
    } else {
        // Place the popup below and to the right of the annotation without
        // getting clipped by page edges.
        //
        // `std::min` and `std::max` keep their first argument unless the
        // second is less or greater, which matters for a NaN.
        let limit = page_width - popup_rect.width();
        let x = if limit < rect.left { limit } else { rect.left };
        let below = rect.bottom - popup_rect.height();
        let y = if below < 0.0 { 0.0 } else { below };
        popup_rect.translate(x, y);
    }

    annot_dict.set_rect_for("Rect", &popup_rect);
    annot_dict.set_for("F", Number::new_int(0));

    let popup_annot = Rc::new(Annot::new(annot_dict, document));
    annot.set_popup_annot(Some(Rc::clone(&popup_annot)));
    Some(popup_annot)
}

/// `GetFieldAttrRecursive` of cpdf_formfield.cpp
/// (`CPDF_FormField::GetFieldAttrForDict`): an attribute of a field, which
/// a field without it has from its /Parent.
fn get_field_attr_for_dict(field_dict: &Rc<Dictionary>, name: &str) -> Option<Object> {
    const GET_FIELD_MAX_RECURSION: i32 = 32;
    let mut field_dict = Rc::clone(field_dict);
    let mut level = 0;
    loop {
        if level > GET_FIELD_MAX_RECURSION {
            return None;
        }
        if let Some(attr) = field_dict.get_direct_object_for(name) {
            return Some(attr);
        }
        field_dict = field_dict.get_dict_for("Parent")?;
        level += 1;
    }
}

/// `GenerateAP`, as far as it needs no fonts: a check box or radio button
/// without an appearance state takes that of its parent. For a text field
/// and for a choice field PDFium generates the appearance
/// (`CPDF_GenerateAP::GenerateFormAP`); that is left out.
fn generate_ap(annot_dict: &Rc<Dictionary>) {
    if annot_dict.get_byte_string_for("Subtype") != "Widget" {
        return;
    }

    let Some(field_type_obj) = get_field_attr_for_dict(annot_dict, "FT") else {
        return;
    };

    let field_type = field_type_obj.get_string();
    if field_type == "Tx" {
        // Left out: `CPDF_GenerateAP::GenerateFormAP(kTextField)`.
        return;
    }

    let flags = get_field_attr_for_dict(annot_dict, "Ff")
        .map_or(0, |field_flags_obj| field_flags_obj.get_integer() as u32);
    if field_type == "Ch" {
        // Left out: `CPDF_GenerateAP::GenerateFormAP(kComboBox or kListBox)`.
        return;
    }

    if field_type != "Btn" {
        return;
    }
    if flags & BUTTON_PUSHBUTTON != 0 {
        return;
    }
    if annot_dict.key_exist("AS") {
        return;
    }

    let Some(parent_dict) = annot_dict.get_dict_for("Parent") else {
        return;
    };
    if !parent_dict.key_exist("AS") {
        return;
    }

    annot_dict.set_for("AS", PdfString::new(parent_dict.get_byte_string_for("AS")));
}

/// `CPDF_AnnotList`: the annotations of a page, in the order of its
/// /Annots, without the popups of the file; after them the popups that
/// PDFium makes itself for the annotations that have /Contents.
#[derive(Debug, Default)]
pub struct AnnotList {
    /// The first `annot_count` elements are from the PDF itself. The rest
    /// are generated pop-up annotations.
    annot_list: Vec<Rc<Annot>>,
    annot_count: usize,
}

impl AnnotList {
    /// `CPDF_AnnotList(CPDF_Page* pPage)`: `page_dict` is the dictionary of
    /// the page and `page_width` its width (`CPDF_Page::GetPageWidth`).
    ///
    /// As in PDFium, making the list changes the document: every
    /// annotation of /Annots that is written in the array itself becomes
    /// an indirect object.
    pub fn new(document: &Document, page_dict: &Dictionary, page_width: f32) -> Self {
        let mut list = AnnotList::default();
        let Some(annots) = page_dict.get_array_for("Annots") else {
            return list;
        };

        // PDFium takes the root for granted.
        let acro_form = document
            .get_root()
            .and_then(|root| root.get_dict_for("AcroForm"));
        let regenerate_ap =
            acro_form.is_some_and(|acro_form| acro_form.get_boolean_for("NeedAppearances", false));
        for i in 0..annots.size() {
            let Some(Object::Dictionary(dict)) = annots.get_direct_object_at(i) else {
                continue;
            };
            let subtype: ByteString = dict.get_byte_string_for("Subtype");
            if subtype == "Popup" {
                // Skip creating Popup annotations in the PDF document since
                // PDFium provides its own Popup annotations.
                continue;
            }
            annots.convert_to_indirect_object_at(i, document.holder());
            list.annot_list
                .push(Rc::new(Annot::new(Rc::clone(&dict), document)));
            // `CPDF_InteractiveForm::IsUpdateAPEnabled()` is true unless an
            // embedder turns it off, which nothing here does.
            if regenerate_ap && subtype == "Widget" && dict.get_dict_for("AP").is_none() {
                generate_ap(&dict);
            }
        }

        list.annot_count = list.annot_list.len();
        for i in 0..list.annot_count {
            let popup_annot = create_popup_annot(document, page_width, &list.annot_list[i]);
            if let Some(popup_annot) = popup_annot {
                list.annot_list.push(popup_annot);
            }
        }
        list
    }

    // Left out: `DisplayAnnots` and `DisplayPass`, see the module.

    /// `CPDF_AnnotList::Count`
    pub fn count(&self) -> usize {
        self.annot_list.len()
    }

    /// `CPDF_AnnotList::GetAt`. `None` for an index that is not below
    /// [`AnnotList::count`], which PDFium does not allow.
    pub fn get_at(&self, index: usize) -> Option<&Rc<Annot>> {
        self.annot_list.get(index)
    }

    /// `CPDF_AnnotList::Contains`
    pub fn contains(&self, annot: &Annot) -> bool {
        self.annot_list
            .iter()
            .any(|candidate| std::ptr::eq(Rc::as_ptr(candidate), annot))
    }

    /// The number of annotations that are of the file: the first of the
    /// list. The rest are the generated popups. (`annot_count_`, which
    /// PDFium keeps to itself.)
    pub fn annot_count(&self) -> usize {
        self.annot_count
    }

    /// The annotations in the order of the list.
    pub fn iter(&self) -> impl Iterator<Item = &Rc<Annot>> {
        self.annot_list.iter()
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfdoc/cpdf_annotlist_unittest.cpp
    //
    // `ClosedPopupAppearanceObjects` is ported without its expectation that
    // the text annotation was given an appearance, and `PopupRendering` is
    // not ported: both need the generation of appearance streams and the
    // renderer.

    use super::*;
    use parser::{Array, Boolean, Reference};

    /// The width of a page without a /MediaBox.
    const PAGE_WIDTH: f32 = 612.0;

    struct Fixture {
        document: Rc<Document>,
        page_dict: Rc<Dictionary>,
    }

    impl Fixture {
        fn new() -> Self {
            let document = Document::new(None, None);
            document.set_root_for_testing(Some(Dictionary::new()));
            Fixture {
                document,
                page_dict: Dictionary::new(),
            }
        }

        fn annots(&self) -> Rc<Array> {
            if let Some(annots) = self.page_dict.get_array_for("Annots") {
                return annots;
            }
            let annots = Array::new();
            self.page_dict.set_for("Annots", &annots);
            annots
        }

        fn add_annotation(&self, subtype: &str) -> Rc<Dictionary> {
            let annotation = Dictionary::new();
            annotation.set_for("Subtype", Name::new(subtype));
            self.annots().append(&annotation);
            annotation
        }

        fn add_text_annotation(&self, contents: &[u8]) -> Rc<Dictionary> {
            let annotation = self.add_annotation("Text");
            annotation.set_for("Contents", PdfString::new(ByteString::from(contents)));
            annotation
        }

        fn list(&self) -> AnnotList {
            AnnotList::new(&self.document, &self.page_dict, PAGE_WIDTH)
        }
    }

    fn get_raw_contents(annotation: &Annot) -> ByteString {
        annotation.get_annot_dict().get_byte_string_for("Contents")
    }

    fn get_decoded_contents(annotation: &Annot) -> String {
        annotation.get_annot_dict().get_unicode_text_for("Contents")
    }

    #[test]
    fn cpdf_annot_list_test_create_popup_annot_from_pdf_encoded() {
        let fixture = Fixture::new();
        let contents: &[u8] = &[b'A', b'a', 0xE4, 0xA0];
        fixture.add_text_annotation(contents);

        let list = fixture.list();

        assert_eq!(list.count(), 2);
        assert_eq!(
            get_raw_contents(list.get_at(1).unwrap()).as_bytes(),
            contents
        );
        assert_eq!(get_decoded_contents(list.get_at(1).unwrap()), "Aaä€");
    }

    #[test]
    fn cpdf_annot_list_test_create_popup_annot_from_unicode() {
        let fixture = Fixture::new();
        let contents: &[u8] = &[
            0xFE, 0xFF, 0x00, b'A', 0x00, b'a', 0x00, 0xE4, 0x20, 0xAC, 0xD8, 0x3C, 0xDF, 0xA8,
        ];
        fixture.add_text_annotation(contents);

        let list = fixture.list();

        assert_eq!(list.count(), 2);
        assert_eq!(
            get_raw_contents(list.get_at(1).unwrap()).as_bytes(),
            contents
        );

        assert_eq!(get_decoded_contents(list.get_at(1).unwrap()), "Aaä€🎨");
    }

    #[test]
    fn cpdf_annot_list_test_create_popup_annot_from_empty_pdf_encoded() {
        let fixture = Fixture::new();
        fixture.add_text_annotation(b"");

        let list = fixture.list();

        assert_eq!(list.count(), 1);
    }

    #[test]
    fn cpdf_annot_list_test_create_popup_annot_from_empty_unicode() {
        let fixture = Fixture::new();
        fixture.add_text_annotation(&[0xFE, 0xFF]);

        let list = fixture.list();

        assert_eq!(list.count(), 1);
    }

    #[test]
    fn cpdf_annot_list_test_create_popup_annot_from_empty_unicoded_with_escape() {
        let fixture = Fixture::new();
        fixture.add_text_annotation(&[0xFE, 0xFF, 0x00, 0x1B, b'j', b'a', 0x00, 0x1B]);

        let list = fixture.list();

        assert_eq!(list.count(), 1);
    }

    #[test]
    fn cpdf_annot_list_test_closed_popup_appearance_objects() {
        let fixture = Fixture::new();
        fixture.add_text_annotation(b"Regression comment");
        {
            let list = fixture.list();
            assert_eq!(list.count(), 2);
            // Not ported: the text annotation has an appearance generated.
            assert!(!list.get_at(1).unwrap().get_annot_dict().key_exist("AP"));
        }
        let object_count = fixture.document.get_last_obj_num();
        for _ in 0..30 {
            let list = fixture.list();
            assert!(!list.get_at(1).unwrap().get_annot_dict().key_exist("AP"));
            assert_eq!(fixture.document.get_last_obj_num(), object_count);
        }
    }

    #[test]
    fn order_and_popups() {
        let fixture = Fixture::new();
        let link = fixture.add_annotation("Link");
        // A popup of the file is left out.
        fixture.add_annotation("Popup");
        // Not a dictionary.
        fixture.annots().append(Number::new_int(7));
        let text = fixture.add_text_annotation(b"note");
        text.set_for("T", PdfString::new("author".into()));
        text.set_rect_for("Rect", &FloatRect::new(100.0, 500.0, 120.0, 520.0));
        // A link has no popup, with contents or without.
        link.set_for("Contents", PdfString::new("link".into()));
        let square = fixture.add_annotation("Square");
        square.set_for("Contents", PdfString::new("square".into()));
        // In the corner at the bottom right: the popup goes above, to the
        // left.
        square.set_rect_for("Rect", &FloatRect::new(500.0, 20.0, 600.0, 120.0));
        // An annotation as an indirect object.
        let highlight = Dictionary::new();
        highlight.set_for("Subtype", Name::new("Highlight"));
        let objnum = fixture.document.add_indirect_object(&highlight);
        fixture
            .annots()
            .append(Reference::new(Some(fixture.document.holder()), objnum));

        let list = fixture.list();
        assert_eq!(list.annot_count(), 4);
        assert_eq!(list.count(), 6);
        let subtypes: Vec<AnnotSubtype> = list.iter().map(|annot| annot.get_subtype()).collect();
        assert_eq!(
            subtypes,
            [
                AnnotSubtype::Link,
                AnnotSubtype::Text,
                AnnotSubtype::Square,
                AnnotSubtype::Highlight,
                AnnotSubtype::Popup,
                AnnotSubtype::Popup,
            ]
        );
        for (index, dict) in [&link, &text, &square, &highlight].into_iter().enumerate() {
            assert!(Rc::ptr_eq(
                list.get_at(index).unwrap().get_annot_dict(),
                dict
            ));
        }
        assert!(list.get_at(6).is_none());

        // The annotations have become indirect objects.
        assert_ne!(link.get_obj_num(), 0);
        assert_ne!(text.get_obj_num(), 0);
        assert_eq!(highlight.get_obj_num(), objnum);
        assert!(fixture.annots().get_object_at(0).unwrap().is_reference());
        // What is not listed is left as it is.
        assert!(fixture.annots().get_object_at(1).unwrap().is_dictionary());

        // The popup of the text annotation: below it.
        let popup = list.get_at(4).unwrap();
        let popup_dict = popup.get_annot_dict();
        assert_eq!(popup_dict.get_name_for("Type"), "Annot");
        assert_eq!(popup_dict.get_byte_string_for("T"), "author");
        assert_eq!(popup_dict.get_byte_string_for("Contents"), "note");
        assert_eq!(popup_dict.get_integer_for("F"), 0);
        assert_eq!(popup.get_rect(), FloatRect::new(100.0, 300.0, 300.0, 500.0));
        assert_eq!(
            list.get_at(1).unwrap().get_popup_annot_rect(),
            Some(popup.get_rect())
        );
        assert!(Rc::ptr_eq(
            &list.get_at(1).unwrap().get_popup_annot().unwrap(),
            popup
        ));
        // That of the square.
        assert_eq!(
            list.get_at(5).unwrap().get_rect(),
            FloatRect::new(400.0, 120.0, 600.0, 320.0)
        );
        assert!(list.get_at(0).unwrap().get_popup_annot_rect().is_none());
        assert!(list.get_at(3).unwrap().get_popup_annot_rect().is_none());

        assert!(list.contains(list.get_at(2).unwrap()));
        let other = Annot::new(Dictionary::new(), &fixture.document);
        assert!(!list.contains(&other));

        // A second list has the same annotations, and new popups.
        let second = fixture.list();
        assert_eq!(second.count(), 6);
        assert!(!second.contains(list.get_at(0).unwrap()));
    }

    #[test]
    fn popup_placement_at_the_page_edges() {
        let fixture = Fixture::new();
        let right = fixture.add_text_annotation(b"right");
        right.set_rect_for("Rect", &FloatRect::new(580.0, 700.0, 600.0, 720.0));
        let bottom = fixture.add_text_annotation(b"bottom");
        bottom.set_rect_for("Rect", &FloatRect::new(10.0, 10.0, 30.0, 30.0));

        let list = fixture.list();
        assert_eq!(list.count(), 4);
        // Kept inside the right edge.
        assert_eq!(
            list.get_at(2).unwrap().get_rect(),
            FloatRect::new(412.0, 500.0, 612.0, 700.0)
        );
        // And inside the bottom edge.
        assert_eq!(
            list.get_at(3).unwrap().get_rect(),
            FloatRect::new(10.0, 0.0, 210.0, 200.0)
        );
    }

    #[test]
    fn no_annots_and_no_root() {
        let document = Document::new(None, None);
        let page_dict = Dictionary::new();
        let list = AnnotList::new(&document, &page_dict, PAGE_WIDTH);
        assert_eq!(list.count(), 0);
        assert_eq!(list.annot_count(), 0);

        let annots = Array::new();
        let annotation = Dictionary::new();
        annotation.set_for("Subtype", Name::new("Widget"));
        annots.append(&annotation);
        page_dict.set_for("Annots", annots);
        let list = AnnotList::new(&document, &page_dict, PAGE_WIDTH);
        assert_eq!(list.count(), 1);
    }

    #[test]
    fn button_takes_the_state_of_its_parent() {
        let fixture = Fixture::new();
        let acro_form = Dictionary::new();
        acro_form.set_for("NeedAppearances", Boolean::new(true));
        fixture
            .document
            .get_root()
            .unwrap()
            .set_for("AcroForm", &acro_form);

        let parent = Dictionary::new();
        parent.set_for("FT", Name::new("Btn"));
        parent.set_for("AS", Name::new("Yes"));

        let button = fixture.add_annotation("Widget");
        button.set_for("Parent", &parent);
        // With an appearance, nothing is done.
        let with_ap = fixture.add_annotation("Widget");
        with_ap.set_for("Parent", &parent);
        with_ap.set_for("AP", Dictionary::new());
        // Nor to a push button.
        let push = fixture.add_annotation("Widget");
        let push_parent = Dictionary::new();
        push_parent.set_for("FT", Name::new("Btn"));
        push_parent.set_for("Ff", Number::new_int(BUTTON_PUSHBUTTON as i32));
        push_parent.set_for("AS", Name::new("Yes"));
        push.set_for("Parent", &push_parent);
        // Nor to a text field.
        let text = fixture.add_annotation("Widget");
        text.set_for("FT", Name::new("Tx"));
        text.set_for("Parent", &parent);

        let list = fixture.list();
        assert_eq!(list.count(), 4);
        assert_eq!(button.get_byte_string_for("AS"), "Yes");
        assert!(!with_ap.key_exist("AS"));
        assert!(!push.key_exist("AS"));
        assert!(!text.key_exist("AS"));

        // Without /NeedAppearances nothing is done either.
        acro_form.set_for("NeedAppearances", Boolean::new(false));
        let other = fixture.add_annotation("Widget");
        other.set_for("Parent", &parent);
        let _ = fixture.list();
        assert!(!other.key_exist("AS"));
    }
}
