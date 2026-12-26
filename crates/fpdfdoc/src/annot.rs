// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfdoc/cpdf_annot.cpp, cpdf_annot.h,
// constants/annotation_flags.h

//! Annotations, as data.
//!
//! Left out is everything that draws: `DrawAppearance`, `DrawInContext`,
//! `GetAPForm` and `ClearCachedAP` with the cache of parsed appearance
//! streams, which need `CPDF_Form` and the renderer.
//!
//! As in PDFium, an annotation that has no appearance is given one when an
//! [`Annot`] is made of it ([`crate::generate_ap`]), which changes the
//! document. From then on [`Annot::get_rect`] of a text markup annotation
//! is the bounding box of its /QuadPoints.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use fxcrt::{ByteString, FloatRect};
use parser::{Array, Boolean, Dictionary, Document, Stream};

use crate::generate_ap::generate_annot_ap;

/// `pdfium::annotation_flags`: the bits of /F.
pub mod annotation_flags {
    pub const INVISIBLE: u32 = 1 << 0;
    pub const HIDDEN: u32 = 1 << 1;
    pub const PRINT: u32 = 1 << 2;
    pub const NO_ZOOM: u32 = 1 << 3;
    pub const NO_ROTATE: u32 = 1 << 4;
    pub const NO_VIEW: u32 = 1 << 5;
    pub const READ_ONLY: u32 = 1 << 6;
    pub const LOCKED: u32 = 1 << 7;
    pub const TOGGLE_NO_VIEW: u32 = 1 << 8;
    pub const LOCKED_CONTENTS: u32 = 1 << 9;
}

/// `kPDFiumKey_HasGeneratedAP`
const PDFIUM_KEY_HAS_GENERATED_AP: &str = "PDFIUM_HasGeneratedAP";

/// `CPDF_Annot::AppearanceMode`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppearanceMode {
    Normal,
    Rollover,
    Down,
}

/// `CPDF_Annot::Subtype`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum AnnotSubtype {
    Unknown = 0,
    Text,
    Link,
    FreeText,
    Line,
    Square,
    Circle,
    Polygon,
    Polyline,
    Highlight,
    Underline,
    Squiggly,
    Strikeout,
    Stamp,
    Caret,
    Ink,
    Popup,
    FileAttachment,
    Sound,
    Movie,
    Widget,
    Screen,
    PrinterMark,
    TrapNet,
    Watermark,
    ThreeD,
    RichMedia,
    XfaWidget,
    Redact,
}

/// The subtypes and their names in a file, in the order of their values.
const SUBTYPE_NAMES: [(AnnotSubtype, &str); 28] = [
    (AnnotSubtype::Text, "Text"),
    (AnnotSubtype::Link, "Link"),
    (AnnotSubtype::FreeText, "FreeText"),
    (AnnotSubtype::Line, "Line"),
    (AnnotSubtype::Square, "Square"),
    (AnnotSubtype::Circle, "Circle"),
    (AnnotSubtype::Polygon, "Polygon"),
    (AnnotSubtype::Polyline, "PolyLine"),
    (AnnotSubtype::Highlight, "Highlight"),
    (AnnotSubtype::Underline, "Underline"),
    (AnnotSubtype::Squiggly, "Squiggly"),
    (AnnotSubtype::Strikeout, "StrikeOut"),
    (AnnotSubtype::Stamp, "Stamp"),
    (AnnotSubtype::Caret, "Caret"),
    (AnnotSubtype::Ink, "Ink"),
    (AnnotSubtype::Popup, "Popup"),
    (AnnotSubtype::FileAttachment, "FileAttachment"),
    (AnnotSubtype::Sound, "Sound"),
    (AnnotSubtype::Movie, "Movie"),
    (AnnotSubtype::Widget, "Widget"),
    (AnnotSubtype::Screen, "Screen"),
    (AnnotSubtype::PrinterMark, "PrinterMark"),
    (AnnotSubtype::TrapNet, "TrapNet"),
    (AnnotSubtype::Watermark, "Watermark"),
    (AnnotSubtype::ThreeD, "3D"),
    (AnnotSubtype::RichMedia, "RichMedia"),
    (AnnotSubtype::XfaWidget, "XFAWidget"),
    (AnnotSubtype::Redact, "Redact"),
];

/// `IsTextMarkupAnnotation`
fn is_text_markup_annotation(subtype: AnnotSubtype) -> bool {
    matches!(
        subtype,
        AnnotSubtype::Highlight
            | AnnotSubtype::Squiggly
            | AnnotSubtype::Strikeout
            | AnnotSubtype::Underline
    )
}

/// `GetAnnotAPInternal`
fn get_annot_ap_internal(
    annot_dict: &Dictionary,
    mode: AppearanceMode,
    fallback_to_normal: bool,
) -> Option<Rc<Stream>> {
    let ap = annot_dict.get_dict_for("AP")?;

    let mut ap_entry = "N";
    if mode == AppearanceMode::Down {
        ap_entry = "D";
    } else if mode == AppearanceMode::Rollover {
        ap_entry = "R";
    }
    if fallback_to_normal && !ap.key_exist(ap_entry) {
        ap_entry = "N";
    }

    let sub = ap.get_direct_object_for(ap_entry)?;
    if let Some(stream) = sub.as_stream() {
        return Some(Rc::clone(stream));
    }

    let dict = sub.as_dictionary()?;

    let mut appearance_state = annot_dict.get_byte_string_for("AS");
    if appearance_state.is_empty() {
        let mut value = annot_dict.get_byte_string_for("V");
        if value.is_empty() {
            value = annot_dict
                .get_dict_for("Parent")
                .map(|parent_dict| parent_dict.get_byte_string_for("V"))
                .unwrap_or_default();
        }
        appearance_state = if !value.is_empty() && dict.key_exist(&value) {
            value
        } else {
            ByteString::from("Off")
        };
    }
    dict.get_stream_for(&appearance_state)
}

/// `GetAnnotAP`: get the AP in an annotation dict for a given appearance
/// mode. If `mode` is not Normal and there is not AP for that mode, falls
/// back to the Normal AP.
///
/// Where the entry of /AP is a dictionary of appearance states, the stream
/// is that of the state /AS, or without one that of the value /V of the
/// annotation or of its /Parent if there is a stream for it, else /Off.
pub fn get_annot_ap(annot_dict: &Dictionary, mode: AppearanceMode) -> Option<Rc<Stream>> {
    get_annot_ap_internal(annot_dict, mode, true)
}

/// `GetAnnotAPNoFallback`: get the AP in an annotation dict for a given
/// appearance mode. No fallbacks to Normal like in [`get_annot_ap`].
pub fn get_annot_ap_no_fallback(
    annot_dict: &Dictionary,
    mode: AppearanceMode,
) -> Option<Rc<Stream>> {
    get_annot_ap_internal(annot_dict, mode, false)
}

/// `CPDF_Annot`: an annotation of a page.
pub struct Annot {
    annot_dict: Rc<Dictionary>,
    /// If set, then this is not a popup annotation.
    popup_annot: RefCell<Option<Rc<Annot>>>,
    subtype: AnnotSubtype,
    is_text_markup_annotation: bool,
    /// `open_state` is only set for popup annotations.
    open_state: Cell<bool>,
    has_generated_ap: Cell<bool>,
}

impl std::fmt::Debug for Annot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Annot")
            .field("subtype", &self.subtype)
            .field("rect", &self.get_rect())
            .field("flags", &self.get_flags())
            .finish_non_exhaustive()
    }
}

impl Annot {
    /// `CPDF_Annot(RetainPtr<CPDF_Dictionary> dict, CPDF_Document*
    /// document)`. The document is what an appearance is generated with.
    pub fn new(dict: Rc<Dictionary>, document: &Document) -> Self {
        let subtype = Self::string_to_annot_subtype(&dict.get_byte_string_for("Subtype"));
        let has_generated_ap = dict.get_boolean_for(PDFIUM_KEY_HAS_GENERATED_AP, false);
        let annot = Annot {
            annot_dict: dict,
            popup_annot: RefCell::new(None),
            subtype,
            is_text_markup_annotation: is_text_markup_annotation(subtype),
            open_state: Cell::new(false),
            has_generated_ap: Cell::new(has_generated_ap),
        };
        annot.generate_ap_if_needed(document);
        annot
    }

    /// `CPDF_Annot::GenerateAPIfNeeded`: makes an appearance stream if
    /// [`should_generate_ap`](Self::should_generate_ap) and there is one
    /// for the subtype.
    pub fn generate_ap_if_needed(&self, document: &Document) {
        if !self.should_generate_ap()
            || !generate_annot_ap(document, &self.annot_dict, self.subtype)
        {
            return;
        }

        self.annot_dict
            .set_for(PDFIUM_KEY_HAS_GENERATED_AP, Boolean::new(true));
        self.has_generated_ap.set(true);
    }

    /// `CPDF_Annot::ShouldGenerateAP`: whether the annotation has no
    /// appearance and is to be drawn.
    pub fn should_generate_ap(&self) -> bool {
        // If AP dictionary exists and defines an appearance for normal mode,
        // we use the appearance defined in the existing AP dictionary.
        let ap = self.annot_dict.get_dict_for("AP");
        if ap.is_some_and(|ap| ap.get_dict_for("N").is_some()) {
            return false;
        }

        // Closed popups are recreated on every render. Generate their
        // appearance only when opened; DrawAppearance() and DrawInContext()
        // retry at that point.
        self.should_draw_annotation()
    }

    /// `CPDF_Annot::ShouldDrawAnnotation`: an annotation that is hidden is
    /// not drawn, nor a popup that is closed.
    pub fn should_draw_annotation(&self) -> bool {
        if self.is_hidden() {
            return false;
        }
        self.open_state.get() || self.subtype != AnnotSubtype::Popup
    }

    /// `CPDF_Annot::GetSubtype`
    pub fn get_subtype(&self) -> AnnotSubtype {
        self.subtype
    }

    /// `CPDF_Annot::RectForDrawing`
    fn rect_for_drawing(&self) -> FloatRect {
        let should_use_quad_points_coords =
            self.is_text_markup_annotation && self.has_generated_ap.get();
        if should_use_quad_points_coords {
            return Self::bounding_rect_from_quad_points(&self.annot_dict);
        }
        self.annot_dict.get_rect_for("Rect")
    }

    /// `CPDF_Annot::GetRect`: the rectangle of the annotation, normalized.
    pub fn get_rect(&self) -> FloatRect {
        let mut rect = self.rect_for_drawing();
        rect.normalize();
        rect
    }

    /// `CPDF_Annot::GetFlags`: the flags (/F), see [`annotation_flags`].
    pub fn get_flags(&self) -> u32 {
        self.annot_dict.get_integer_for("F") as u32
    }

    /// `CPDF_Annot::GetAnnotDict` (`GetMutableAnnotDict`)
    pub fn get_annot_dict(&self) -> &Rc<Dictionary> {
        &self.annot_dict
    }

    /// `CPDF_Annot::IsHidden`
    pub fn is_hidden(&self) -> bool {
        self.get_flags() & annotation_flags::HIDDEN != 0
    }

    // Left out: `DrawAppearance`, `DrawInContext`, `ClearCachedAP` and
    // `GetAPForm`. What `GetAPForm` parses is the stream that
    // `get_annot_ap(annot.get_annot_dict(), mode)` gives.

    /// `CPDF_Annot::SetOpenState`
    pub fn set_open_state(&self, open_state: bool) {
        self.open_state.set(open_state);
    }

    /// `CPDF_Annot::SetPopupAnnotOpenState`
    pub fn set_popup_annot_open_state(&self, open_state: bool) {
        if let Some(popup_annot) = &*self.popup_annot.borrow() {
            popup_annot.set_open_state(open_state);
        }
    }

    /// `CPDF_Annot::GetPopupAnnotRect`
    pub fn get_popup_annot_rect(&self) -> Option<FloatRect> {
        self.popup_annot
            .borrow()
            .as_ref()
            .map(|popup_annot| popup_annot.get_rect())
    }

    /// `CPDF_Annot::SetPopupAnnot`
    pub fn set_popup_annot(&self, annot: Option<Rc<Annot>>) {
        *self.popup_annot.borrow_mut() = annot;
    }

    /// The popup that `set_popup_annot` gave the annotation. PDFium has no
    /// getter for it.
    pub fn get_popup_annot(&self) -> Option<Rc<Annot>> {
        self.popup_annot.borrow().clone()
    }

    /// `CPDF_Annot::RectFromQuadPointsArray`: the quadrilateral `index` of
    /// a /QuadPoints array as a rectangle.
    pub fn rect_from_quad_points_array(array: &Array, index: usize) -> FloatRect {
        debug_assert!(index < array.size() / 8);

        // QuadPoints are defined with 4 pairs of numbers
        // ([ pair0, pair1, pair2, pair3 ]), where
        // pair0 = top_left
        // pair1 = top_right
        // pair2 = bottom_left
        // pair3 = bottom_right
        //
        // On the other hand, /Rect is defined as 2 pairs [pair0, pair1] where:
        // pair0 = bottom_left
        // pair1 = top_right.

        let base = index.saturating_mul(8);
        FloatRect::new(
            array.get_float_at(base.saturating_add(4)),
            array.get_float_at(base.saturating_add(5)),
            array.get_float_at(base.saturating_add(2)),
            array.get_float_at(base.saturating_add(3)),
        )
    }

    /// `CPDF_Annot::BoundingRectFromQuadPoints`: the rectangle around all
    /// the /QuadPoints of an annotation.
    pub fn bounding_rect_from_quad_points(annot_dict: &Dictionary) -> FloatRect {
        let mut ret = FloatRect::default();
        let Some(array) = annot_dict.get_array_for("QuadPoints") else {
            return ret;
        };
        let quad_point_count = Self::quad_point_count(&array);
        if quad_point_count == 0 {
            return ret;
        }

        ret = Self::rect_from_quad_points_array(&array, 0);
        for i in 1..quad_point_count {
            let rect = Self::rect_from_quad_points_array(&array, i);
            ret.union(&rect);
        }
        ret
    }

    /// `CPDF_Annot::RectFromQuadPoints`: the quadrilateral `index` of the
    /// /QuadPoints of an annotation as a rectangle; empty if there is none.
    pub fn rect_from_quad_points(annot_dict: &Dictionary, index: usize) -> FloatRect {
        let Some(array) = annot_dict.get_array_for("QuadPoints") else {
            return FloatRect::default();
        };
        let quad_point_count = Self::quad_point_count(&array);
        if index >= quad_point_count {
            return FloatRect::default();
        }
        Self::rect_from_quad_points_array(&array, index)
    }

    /// `CPDF_Annot::StringToAnnotSubtype`
    pub fn string_to_annot_subtype(subtype: &ByteString) -> AnnotSubtype {
        SUBTYPE_NAMES
            .iter()
            .find(|(_, name)| *subtype == *name)
            .map_or(AnnotSubtype::Unknown, |(subtype, _)| *subtype)
    }

    /// `CPDF_Annot::AnnotSubtypeToString`
    pub fn annot_subtype_to_string(subtype: AnnotSubtype) -> ByteString {
        SUBTYPE_NAMES
            .iter()
            .find(|(candidate, _)| *candidate == subtype)
            .map(|(_, name)| ByteString::from(*name))
            .unwrap_or_default()
    }

    /// `CPDF_Annot::QuadPointCount`
    pub fn quad_point_count(array: &Array) -> usize {
        array.size() / 8
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfdoc/cpdf_annot_unittest.cpp

    use super::*;
    use parser::{Boolean, IndirectObjectHolder, Name, Number, PdfString, Reference};

    fn create_quad_point_array_from_vector(points: &[i32]) -> Rc<Array> {
        let array = Array::new();
        for &point in points {
            array.append(Number::new_float(point as f32));
        }
        array
    }

    fn assert_rect(rect: FloatRect, left: f32, bottom: f32, right: f32, top: f32) {
        assert_eq!(rect.left, left);
        assert_eq!(rect.bottom, bottom);
        assert_eq!(rect.right, right);
        assert_eq!(rect.top, top);
    }

    #[test]
    fn cpdf_annot_test_rect_from_quad_points_array() {
        let array =
            create_quad_point_array_from_vector(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 7, 6, 5, 4, 3, 2, 1]);
        let rect = Annot::rect_from_quad_points_array(&array, 0);
        assert_rect(rect, 4.0, 5.0, 2.0, 3.0);
        let rect = Annot::rect_from_quad_points_array(&array, 1);
        assert_rect(rect, 4.0, 3.0, 6.0, 5.0);
    }

    #[test]
    fn cpdf_annot_test_bounding_rect_from_quad_points() {
        let dict = Dictionary::new();
        let rect = Annot::bounding_rect_from_quad_points(&dict);
        assert_rect(rect, 0.0, 0.0, 0.0, 0.0);

        dict.set_for(
            "QuadPoints",
            create_quad_point_array_from_vector(&[0, 1, 2]),
        );
        let rect = Annot::bounding_rect_from_quad_points(&dict);
        assert_rect(rect, 0.0, 0.0, 0.0, 0.0);

        dict.set_for(
            "QuadPoints",
            create_quad_point_array_from_vector(&[0, 1, 2, 3, 4, 5, 6, 7]),
        );
        let rect = Annot::bounding_rect_from_quad_points(&dict);
        assert_rect(rect, 4.0, 5.0, 2.0, 3.0);

        dict.set_for(
            "QuadPoints",
            create_quad_point_array_from_vector(&[
                0, 1, 2, 3, 4, 5, 6, 7, 8, 7, 6, 5, 4, 3, 2, 1, 9, 2, 5, 7, 3, 6, 4, 1,
            ]),
        );
        let rect = Annot::bounding_rect_from_quad_points(&dict);
        assert_rect(rect, 2.0, 3.0, 6.0, 7.0);
    }

    #[test]
    fn cpdf_annot_test_rect_from_quad_points() {
        let dict = Dictionary::new();
        let rect = Annot::rect_from_quad_points(&dict, 0);
        assert_rect(rect, 0.0, 0.0, 0.0, 0.0);
        let rect = Annot::rect_from_quad_points(&dict, 5);
        assert_rect(rect, 0.0, 0.0, 0.0, 0.0);

        dict.set_for(
            "QuadPoints",
            create_quad_point_array_from_vector(&[0, 1, 2, 3, 4, 5, 6, 7]),
        );
        let rect = Annot::rect_from_quad_points(&dict, 0);
        assert_rect(rect, 4.0, 5.0, 2.0, 3.0);
        let rect = Annot::rect_from_quad_points(&dict, 5);
        assert_rect(rect, 0.0, 0.0, 0.0, 0.0);

        dict.set_for(
            "QuadPoints",
            create_quad_point_array_from_vector(&[
                0, 1, 2, 3, 4, 5, 6, 7, 8, 7, 6, 5, 4, 3, 2, 1, 9, 2, 5, 7, 3, 6, 4, 1,
            ]),
        );
        let rect = Annot::rect_from_quad_points(&dict, 0);
        assert_rect(rect, 4.0, 5.0, 2.0, 3.0);
        let rect = Annot::rect_from_quad_points(&dict, 1);
        assert_rect(rect, 4.0, 3.0, 6.0, 5.0);
        let rect = Annot::rect_from_quad_points(&dict, 2);
        assert_rect(rect, 3.0, 6.0, 5.0, 7.0);
    }

    #[test]
    fn cpdf_annot_test_quad_point_count() {
        let array = create_quad_point_array_from_vector(&[]);
        assert_eq!(Annot::quad_point_count(&array), 0);

        for _ in 0..7 {
            array.append(Number::new_int(0));
            assert_eq!(Annot::quad_point_count(&array), 0);
        }
        for _ in 0..8 {
            array.append(Number::new_int(0));
            assert_eq!(Annot::quad_point_count(&array), 1);
        }
        for _ in 0..50 {
            array.append(Number::new_int(0));
        }
        assert_eq!(Annot::quad_point_count(&array), 8);
    }

    #[test]
    fn subtype_names() {
        for (subtype, name) in SUBTYPE_NAMES {
            assert_eq!(Annot::string_to_annot_subtype(&name.into()), subtype);
            assert_eq!(Annot::annot_subtype_to_string(subtype), name);
        }
        for (value, (subtype, _)) in SUBTYPE_NAMES.iter().enumerate() {
            assert_eq!(*subtype as usize, value + 1);
        }
        assert_eq!(AnnotSubtype::Redact as u8, 28);
        assert_eq!(
            Annot::string_to_annot_subtype(&"Polyline".into()),
            AnnotSubtype::Unknown
        );
        assert_eq!(
            Annot::string_to_annot_subtype(&"".into()),
            AnnotSubtype::Unknown
        );
        assert!(Annot::annot_subtype_to_string(AnnotSubtype::Unknown).is_empty());
    }

    #[test]
    fn subtype_rect_flags() {
        let doc = Document::new(None, None);
        let dict = Dictionary::new();
        dict.set_for("Subtype", Name::new("Highlight"));
        // Not normalized.
        dict.set_rect_for("Rect", &FloatRect::new(50.0, 60.0, 10.0, 20.0));
        dict.set_for(
            "F",
            Number::new_int((annotation_flags::PRINT | annotation_flags::HIDDEN) as i32),
        );
        dict.set_for(
            "QuadPoints",
            create_quad_point_array_from_vector(&[0, 1, 2, 3, 4, 5, 6, 7]),
        );
        let annot = Annot::new(Rc::clone(&dict), &doc);
        assert_eq!(annot.get_subtype(), AnnotSubtype::Highlight);
        assert_eq!(annot.get_rect(), FloatRect::new(10.0, 20.0, 50.0, 60.0));
        assert_eq!(annot.get_flags(), 6);
        assert!(annot.is_hidden());
        assert!(!annot.should_draw_annotation());
        assert!(!annot.should_generate_ap());
        assert!(Rc::ptr_eq(annot.get_annot_dict(), &dict));

        // With PDFium's mark of a generated appearance, the rectangle of a
        // text markup annotation is that of its quad points.
        dict.set_for(PDFIUM_KEY_HAS_GENERATED_AP, Boolean::new(true));
        dict.set_for("F", Number::new_int(0));
        let annot = Annot::new(Rc::clone(&dict), &doc);
        assert_eq!(annot.get_rect(), FloatRect::new(2.0, 3.0, 4.0, 5.0));
        assert!(annot.should_draw_annotation());
        // It is shown now, so it was given one.
        assert!(annot.has_generated_ap.get());
        assert!(!annot.should_generate_ap());
        assert!(dict.get_dict_for("AP").unwrap().key_exist("N"));

        // Not that of another annotation.
        dict.set_for("Subtype", Name::new("Square"));
        let annot = Annot::new(Rc::clone(&dict), &doc);
        assert_eq!(annot.get_rect(), FloatRect::new(10.0, 20.0, 50.0, 60.0));

        // An annotation with a normal appearance needs none generated.
        let ap = Dictionary::new();
        ap.set_for("N", Dictionary::new());
        dict.set_for("AP", ap);
        assert!(!annot.should_generate_ap());
    }

    #[test]
    fn popup_state() {
        let doc = Document::new(None, None);
        let dict = Dictionary::new();
        dict.set_for("Subtype", Name::new("Text"));
        let annot = Annot::new(dict, &doc);
        assert!(annot.get_popup_annot_rect().is_none());
        annot.set_popup_annot_open_state(true);

        let popup_dict = Dictionary::new();
        popup_dict.set_for("Subtype", Name::new("Popup"));
        popup_dict.set_rect_for("Rect", &FloatRect::new(0.0, 0.0, 200.0, 200.0));
        let popup = Rc::new(Annot::new(popup_dict, &doc));
        assert_eq!(popup.get_subtype(), AnnotSubtype::Popup);
        // A popup is closed at first, and not drawn.
        assert!(!popup.should_draw_annotation());
        assert!(!popup.should_generate_ap());

        annot.set_popup_annot(Some(Rc::clone(&popup)));
        assert_eq!(
            annot.get_popup_annot_rect(),
            Some(FloatRect::new(0.0, 0.0, 200.0, 200.0))
        );
        annot.set_popup_annot_open_state(true);
        assert!(popup.should_draw_annotation());
        assert!(popup.should_generate_ap());
        annot.set_popup_annot_open_state(false);
        assert!(!popup.should_draw_annotation());
        assert!(Rc::ptr_eq(&annot.get_popup_annot().unwrap(), &popup));
    }

    /// A stream as an indirect object, and a reference to it.
    fn new_stream(holder: &Rc<IndirectObjectHolder>, data: &[u8]) -> (Rc<Stream>, Rc<Reference>) {
        let stream = Stream::from_span(data);
        let objnum = holder.add_indirect_object(&stream);
        (stream, Reference::new(Some(holder), objnum))
    }

    #[test]
    fn appearance_stream_for_a_mode() {
        let holder = IndirectObjectHolder::new();
        let dict = Dictionary::new();
        assert!(get_annot_ap(&dict, AppearanceMode::Normal).is_none());

        let ap = Dictionary::new();
        dict.set_for("AP", &ap);
        assert!(get_annot_ap(&dict, AppearanceMode::Normal).is_none());

        let (normal, normal_ref) = new_stream(&holder, b"n");
        let (down, down_ref) = new_stream(&holder, b"d");
        ap.set_for("N", normal_ref);
        ap.set_for("D", down_ref);

        let found = get_annot_ap(&dict, AppearanceMode::Normal).unwrap();
        assert!(Rc::ptr_eq(&found, &normal));
        let found = get_annot_ap(&dict, AppearanceMode::Down).unwrap();
        assert!(Rc::ptr_eq(&found, &down));
        // No rollover appearance: the normal one, unless that is not asked
        // for.
        let found = get_annot_ap(&dict, AppearanceMode::Rollover).unwrap();
        assert!(Rc::ptr_eq(&found, &normal));
        assert!(get_annot_ap_no_fallback(&dict, AppearanceMode::Rollover).is_none());
        let found = get_annot_ap_no_fallback(&dict, AppearanceMode::Down).unwrap();
        assert!(Rc::ptr_eq(&found, &down));

        // An entry that is neither a stream nor a dictionary.
        ap.set_for("R", Number::new_int(1));
        assert!(get_annot_ap(&dict, AppearanceMode::Rollover).is_none());
    }

    #[test]
    fn appearance_stream_for_a_state() {
        let holder = IndirectObjectHolder::new();
        let dict = Dictionary::new();
        let ap = Dictionary::new();
        dict.set_for("AP", &ap);
        let states = Dictionary::new();
        ap.set_for("N", &states);
        let (on, on_ref) = new_stream(&holder, b"on");
        let (off, off_ref) = new_stream(&holder, b"off");
        states.set_for("Yes", on_ref);
        states.set_for("Off", off_ref);

        // Without a state and a value: /Off.
        let found = get_annot_ap(&dict, AppearanceMode::Normal).unwrap();
        assert!(Rc::ptr_eq(&found, &off));

        // The state decides.
        dict.set_for("AS", Name::new("Yes"));
        let found = get_annot_ap(&dict, AppearanceMode::Normal).unwrap();
        assert!(Rc::ptr_eq(&found, &on));
        dict.set_for("AS", Name::new("Missing"));
        assert!(get_annot_ap(&dict, AppearanceMode::Normal).is_none());
        dict.remove_for("AS");

        // Without a state, the value, if there is a stream for it.
        dict.set_for("V", Name::new("Yes"));
        let found = get_annot_ap(&dict, AppearanceMode::Normal).unwrap();
        assert!(Rc::ptr_eq(&found, &on));
        dict.set_for("V", PdfString::new("Other".into()));
        let found = get_annot_ap(&dict, AppearanceMode::Normal).unwrap();
        assert!(Rc::ptr_eq(&found, &off));
        dict.remove_for("V");

        // Or the value of the parent.
        let parent = Dictionary::new();
        parent.set_for("V", Name::new("Yes"));
        dict.set_for("Parent", parent);
        let found = get_annot_ap(&dict, AppearanceMode::Normal).unwrap();
        assert!(Rc::ptr_eq(&found, &on));
    }
}
