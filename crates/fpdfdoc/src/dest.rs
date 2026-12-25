// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfdoc/cpdf_dest.cpp, cpdf_dest.h

//! Destinations.

use std::rc::Rc;

use parser::{Array, Document, Object, to_array, to_name, to_number};

use crate::name_tree::NameTree;

/// `kZoomModes`: indexed by the `PDFDEST_VIEW_*` constants.
const ZOOM_MODES: [&str; 9] = [
    "Unknown", "XYZ", "Fit", "FitH", "FitV", "FitR", "FitB", "FitBH", "FitBV",
];

/// `kZoomModeMaxParamCount`: indexed by the `PDFDEST_VIEW_*` constants.
const ZOOM_MODE_MAX_PARAM_COUNT: [u8; 9] = [0, 3, 0, 1, 1, 4, 0, 1, 1];

/// `PDFDEST_VIEW_UNKNOWN_MODE` of public/fpdf_doc.h: what
/// [`Dest::get_zoom_mode`] returns.
pub const PDFDEST_VIEW_UNKNOWN_MODE: i32 = 0;
/// `PDFDEST_VIEW_XYZ`
pub const PDFDEST_VIEW_XYZ: i32 = 1;
/// `PDFDEST_VIEW_FIT`
pub const PDFDEST_VIEW_FIT: i32 = 2;
/// `PDFDEST_VIEW_FITH`
pub const PDFDEST_VIEW_FITH: i32 = 3;
/// `PDFDEST_VIEW_FITV`
pub const PDFDEST_VIEW_FITV: i32 = 4;
/// `PDFDEST_VIEW_FITR`
pub const PDFDEST_VIEW_FITR: i32 = 5;
/// `PDFDEST_VIEW_FITB`
pub const PDFDEST_VIEW_FITB: i32 = 6;
/// `PDFDEST_VIEW_FITBH`
pub const PDFDEST_VIEW_FITBH: i32 = 7;
/// `PDFDEST_VIEW_FITBV`
pub const PDFDEST_VIEW_FITBV: i32 = 8;

/// What `CPDF_Dest::GetXYZ` gives for an /XYZ destination: the position and
/// the zoom, each of which the destination may leave as it is (`None`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DestXyz {
    pub x: Option<f32>,
    pub y: Option<f32>,
    /// A zoom value of 0 is equivalent to a null value, so it is `None`.
    pub zoom: Option<f32>,
}

/// `CPDF_Dest`: a destination, which is an array, or nothing.
#[derive(Debug, Clone, Default)]
pub struct Dest {
    array: Option<Rc<Array>>,
}

impl Dest {
    /// `CPDF_Dest(RetainPtr<const CPDF_Array> pArray)`
    pub fn new(array: Option<Rc<Array>>) -> Self {
        Dest { array }
    }

    /// `CPDF_Dest::Create`: use when `dest` is an object of an unknown type.
    /// A string or a name is looked up as a named destination.
    pub fn create(doc: &Document, dest: Option<Object>) -> Dest {
        let Some(dest) = dest else {
            return Dest::new(None);
        };

        if dest.is_string() || dest.is_name() {
            return Dest::new(NameTree::lookup_named_dest(doc, &dest.get_string()));
        }

        Dest::new(to_array(Some(dest)))
    }

    /// `CPDF_Dest::GetArray`
    pub fn get_array(&self) -> Option<&Rc<Array>> {
        self.array.as_ref()
    }

    /// `CPDF_Dest::GetDestPageIndex`: the index of the page, which the
    /// destination gives as a number or as a reference to the page. -1 if
    /// it gives none, or one that is not a page of the document.
    pub fn get_dest_page_index(&self, doc: &Document) -> i32 {
        let Some(array) = &self.array else {
            return -1;
        };

        let Some(page) = array.get_direct_object_at(0) else {
            return -1;
        };

        if page.is_number() {
            return page.get_integer();
        }

        if !page.is_dictionary() {
            return -1;
        }

        doc.get_page_index(page.get_obj_num())
    }

    /// `CPDF_Dest::GetScrollPositionArray`
    pub fn get_scroll_position_array(&self) -> Vec<f32> {
        let mut result = Vec::new();
        if let Some(array) = &self.array {
            // Skip over index 0 which contains destination page details, and
            // index 1 which contains a parameter that describes the rest of
            // the array.
            for i in 2..array.size() {
                result.push(array.get_float_at(i));
            }
        }
        result
    }

    /// `CPDF_Dest::GetZoomMode`: the zoom mode, as one of the
    /// `PDFDEST_VIEW_*` values.
    pub fn get_zoom_mode(&self) -> i32 {
        let Some(array) = &self.array else {
            return 0;
        };

        let Some(mode_obj) = array.get_direct_object_at(1) else {
            return 0;
        };

        let mode = mode_obj.get_string();
        for (i, zoom_mode) in ZOOM_MODES.iter().enumerate().skip(1) {
            if mode == *zoom_mode {
                return i as i32;
            }
        }

        0
    }

    /// `CPDF_Dest::GetXYZ`: the parameters of an /XYZ destination. `None`
    /// for another destination, or one with fewer than three parameters.
    pub fn get_xyz(&self) -> Option<DestXyz> {
        let array = self.array.as_ref()?;

        if array.size() < 5 {
            return None;
        }

        let xyz = to_name(array.get_direct_object_at(1))?;
        if xyz.get_string() != "XYZ" {
            return None;
        }

        let num_x = to_number(array.get_direct_object_at(2));
        let num_y = to_number(array.get_direct_object_at(3));
        let num_zoom = to_number(array.get_direct_object_at(4));

        // If the value is a CPDF_Null then ToNumber will return nullptr.
        Some(DestXyz {
            x: num_x.map(|num| num.get_number()),
            y: num_y.map(|num| num.get_number()),
            // A zoom value of 0 is equivalent to a null value, so treat it
            // as a null.
            zoom: num_zoom
                .map(|num| num.get_number())
                .filter(|&num| num != 0.0),
        })
    }

    /// `CPDF_Dest::GetNumParams`: how many parameters the zoom mode of the
    /// destination takes, of those that the array has.
    pub fn get_num_params(&self) -> usize {
        let Some(array) = &self.array else {
            return 0;
        };
        if array.size() < 2 {
            return 0;
        }

        let max_params_for_fit_type = ZOOM_MODE_MAX_PARAM_COUNT
            .get(self.get_zoom_mode() as usize)
            .copied()
            .unwrap_or(0) as usize;
        let num_params_in_array = array.size() - 2;
        max_params_for_fit_type.min(num_params_in_array)
    }

    /// `CPDF_Dest::GetParam`
    pub fn get_param(&self, index: usize) -> f32 {
        match &self.array {
            Some(array) => array.get_float_at(index.saturating_add(2)),
            None => 0.0,
        }
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfdoc/cpdf_dest_unittest.cpp

    use super::*;
    use parser::{Dictionary, Name, Null, Number, PdfString, Reference};

    #[test]
    fn cpdf_dest_test_get_xyz() {
        // `array` must outlive `dest`.
        let array = Array::new();
        array.append(Number::new_int(0)); // Page Index.
        array.append(Name::new("XYZ"));
        array.append(Number::new_int(4)); // X
        {
            let dest = Dest::new(None);
            assert!(dest.get_xyz().is_none());
        }
        {
            // Not enough entries.
            let dest = Dest::new(Some(Rc::clone(&array)));
            assert!(dest.get_xyz().is_none());
        }
        array.append(Number::new_int(5)); // Y
        array.append(Number::new_int(6)); // Zoom.
        {
            let dest = Dest::new(Some(Rc::clone(&array)));
            let xyz = dest.get_xyz().expect("xyz");
            assert_eq!(xyz.x, Some(4.0));
            assert_eq!(xyz.y, Some(5.0));
            assert_eq!(xyz.zoom, Some(6.0));
        }
        // Set zoom to 0.
        array.set_at(4, Number::new_int(0));
        {
            let dest = Dest::new(Some(Rc::clone(&array)));
            let xyz = dest.get_xyz().expect("xyz");
            assert!(xyz.zoom.is_none());
        }
        // Set values to null.
        array.set_at(2, Null::new());
        array.set_at(3, Null::new());
        array.set_at(4, Null::new());
        {
            let dest = Dest::new(Some(Rc::clone(&array)));
            let xyz = dest.get_xyz().expect("xyz");
            assert!(xyz.x.is_none());
            assert!(xyz.y.is_none());
            assert!(xyz.zoom.is_none());
        }
    }

    #[test]
    fn zoom_mode_and_params() {
        let dest = Dest::new(None);
        assert_eq!(dest.get_zoom_mode(), PDFDEST_VIEW_UNKNOWN_MODE);
        assert_eq!(dest.get_num_params(), 0);
        assert_eq!(dest.get_param(0), 0.0);
        assert!(dest.get_scroll_position_array().is_empty());

        let array = Array::new();
        array.append(Number::new_int(3));
        array.append(Name::new("FitR"));
        for value in [10, 20, 30, 40, 50] {
            array.append(Number::new_int(value));
        }
        let dest = Dest::new(Some(Rc::clone(&array)));
        assert_eq!(dest.get_zoom_mode(), PDFDEST_VIEW_FITR);
        assert_eq!(dest.get_num_params(), 4);
        assert_eq!(dest.get_param(3), 40.0);
        assert_eq!(
            dest.get_scroll_position_array(),
            vec![10.0, 20.0, 30.0, 40.0, 50.0]
        );

        array.set_at(1, Name::new("FitBH"));
        assert_eq!(dest.get_zoom_mode(), PDFDEST_VIEW_FITBH);
        assert_eq!(dest.get_num_params(), 1);

        array.set_at(1, Name::new("Fit"));
        assert_eq!(dest.get_zoom_mode(), PDFDEST_VIEW_FIT);
        assert_eq!(dest.get_num_params(), 0);

        array.set_at(1, Name::new("Nothing"));
        assert_eq!(dest.get_zoom_mode(), PDFDEST_VIEW_UNKNOWN_MODE);
        assert_eq!(dest.get_num_params(), 0);
    }

    #[test]
    fn dest_page_index() {
        let doc = Document::new(None, None);
        let root = Dictionary::new();
        let pages = Dictionary::new();
        let kids = Array::new();
        let mut page_numbers = Vec::new();
        for _ in 0..3 {
            let page = Dictionary::new();
            page.set_for("Type", Name::new("Page"));
            let objnum = doc.add_indirect_object(&page);
            kids.append(Reference::new(Some(doc.holder()), objnum));
            page_numbers.push(objnum);
        }
        pages.set_for("Type", Name::new("Pages"));
        pages.set_for("Kids", kids);
        pages.set_for("Count", Number::new_int(3));
        root.set_for("Pages", pages);
        doc.set_root_for_testing(Some(root));
        doc.resize_page_list_for_testing(3);

        // No array, an empty one, and one that does not start with a page.
        assert_eq!(Dest::new(None).get_dest_page_index(&doc), -1);
        let array = Array::new();
        assert_eq!(
            Dest::new(Some(Rc::clone(&array))).get_dest_page_index(&doc),
            -1
        );
        array.append(Name::new("Fit"));
        assert_eq!(
            Dest::new(Some(Rc::clone(&array))).get_dest_page_index(&doc),
            -1
        );

        // A page number, as remote destinations have.
        array.set_at(0, Number::new_int(7));
        assert_eq!(
            Dest::new(Some(Rc::clone(&array))).get_dest_page_index(&doc),
            7
        );

        // A reference to a page.
        array.set_at(0, Reference::new(Some(doc.holder()), page_numbers[2]));
        assert_eq!(
            Dest::new(Some(Rc::clone(&array))).get_dest_page_index(&doc),
            2
        );

        // A reference to nothing.
        array.set_at(0, Reference::new(Some(doc.holder()), 999));
        assert_eq!(
            Dest::new(Some(Rc::clone(&array))).get_dest_page_index(&doc),
            -1
        );

        // `create` takes an array as it is, and nothing else but a name.
        let dest = Dest::create(&doc, Some(Object::from(&array)));
        assert!(Rc::ptr_eq(dest.get_array().unwrap(), &array));
        assert!(Dest::create(&doc, None).get_array().is_none());
        assert!(
            Dest::create(&doc, Some(Object::from(Number::new_int(1))))
                .get_array()
                .is_none()
        );
        assert!(
            Dest::create(&doc, Some(Object::from(PdfString::new("nowhere".into()))))
                .get_array()
                .is_none()
        );
    }
}
