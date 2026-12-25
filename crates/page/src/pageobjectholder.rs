// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_pageobjectholder.cpp,
// cpdf_pageobjectholder.h, cpdf_transparency.h

//! `CPDF_PageObjectHolder`: what a page and a form have in common: a list of
//! page objects, the resources, and what was found out about them while the
//! content was parsed.
//!
//! Left out is what only content generation uses: the maps of the resources
//! it made, the dirty streams, the removed resources, and inserting and
//! removing objects.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use fxcrt::extension::{fxsys_safe_eq, fxsys_safe_lt};
use fxcrt::{FloatRect, Matrix};
use fxge::dib::BlendMode;
use parser::{Dictionary, Document};

use crate::pageobject::{NO_CONTENT_STREAM, PageObject};

/// `GraphicsData`: what tells the graphics state dictionaries that content
/// generation makes apart. Its order has a place for NaNs.
#[derive(Debug, Clone, Copy)]
pub struct GraphicsData {
    pub fill_alpha: f32,
    pub stroke_alpha: f32,
    pub blend_type: BlendMode,
}

impl Ord for GraphicsData {
    fn cmp(&self, other: &Self) -> Ordering {
        let compare = |a: f32, b: f32| {
            if fxsys_safe_eq(a, b) {
                Ordering::Equal
            } else if fxsys_safe_lt(a, b) {
                Ordering::Less
            } else {
                Ordering::Greater
            }
        };
        compare(self.fill_alpha, other.fill_alpha)
            .then_with(|| compare(self.stroke_alpha, other.stroke_alpha))
            .then_with(|| self.blend_type.cmp(&other.blend_type))
    }
}

impl PartialOrd for GraphicsData {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for GraphicsData {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for GraphicsData {}

/// `CPDF_Transparency`: whether a page or a form is a transparency group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Transparency {
    group: bool,
    isolated: bool,
}

impl Transparency {
    /// `CPDF_Transparency::IsGroup`
    pub fn is_group(&self) -> bool {
        self.group
    }

    /// `CPDF_Transparency::IsIsolated`
    pub fn is_isolated(&self) -> bool {
        self.isolated
    }

    /// `CPDF_Transparency::SetGroup`
    pub fn set_group(&mut self) {
        self.group = true;
    }

    /// `CPDF_Transparency::SetIsolated`
    pub fn set_isolated(&mut self) {
        self.isolated = true;
    }
}

/// `CPDF_PageObjectHolder::ParseState`. As the content is parsed without a
/// pause, `kParsing` is only seen while that happens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ParseState {
    #[default]
    NotParsed,
    Parsing,
    Parsed,
}

/// `CPDF_PageObjectHolder::CTMMap`: the current transformation matrix at the
/// end of each content stream, by its index.
pub type CtmMap = BTreeMap<i32, Matrix>;

/// `CPDF_PageObjectHolder`
///
/// It has the objects in handles, so that whoever takes the content apart,
/// such as text extraction, can keep them.
#[derive(Debug)]
pub struct PageObjectHolder {
    pub(crate) page_resources: Option<Rc<Dictionary>>,
    pub(crate) resources: Option<Rc<Dictionary>>,
    pub(crate) bbox: FloatRect,
    pub(crate) transparency: Transparency,
    background_alpha_needed: bool,
    pub(crate) parse_state: ParseState,
    dict: Rc<Dictionary>,
    document: Weak<Document>,
    mask_bounding_boxes: Vec<FloatRect>,
    page_object_list: Vec<Rc<PageObject>>,
    pub(crate) all_ctms: CtmMap,
}

impl PageObjectHolder {
    /// `CPDF_PageObjectHolder(CPDF_Document* doc, RetainPtr<CPDF_Dictionary>
    /// dict, RetainPtr<CPDF_Dictionary> pPageResources,
    /// RetainPtr<CPDF_Dictionary> pResources)`
    pub fn new(
        doc: &Rc<Document>,
        dict: Rc<Dictionary>,
        page_resources: Option<Rc<Dictionary>>,
        resources: Option<Rc<Dictionary>>,
    ) -> Self {
        PageObjectHolder {
            page_resources,
            resources,
            bbox: FloatRect::default(),
            transparency: Transparency::default(),
            background_alpha_needed: false,
            parse_state: ParseState::NotParsed,
            dict,
            document: Rc::downgrade(doc),
            mask_bounding_boxes: Vec::new(),
            page_object_list: Vec::new(),
            all_ctms: CtmMap::new(),
        }
    }

    /// `CPDF_PageObjectHolder::GetParseState`
    pub fn get_parse_state(&self) -> ParseState {
        self.parse_state
    }

    /// `CPDF_PageObjectHolder::GetDocument`: the document, while it is there.
    pub fn get_document(&self) -> Option<Rc<Document>> {
        self.document.upgrade()
    }

    /// `CPDF_PageObjectHolder::GetDict`: the dictionary of the page or of
    /// the form's stream.
    pub fn get_dict(&self) -> &Rc<Dictionary> {
        &self.dict
    }

    /// `CPDF_PageObjectHolder::GetResources`
    pub fn get_resources(&self) -> Option<&Rc<Dictionary>> {
        self.resources.as_ref()
    }

    /// `CPDF_PageObjectHolder::SetResources`
    pub fn set_resources(&mut self, dict: Option<Rc<Dictionary>>) {
        self.resources = dict;
    }

    /// `CPDF_PageObjectHolder::GetPageResources`: the resources of the page
    /// that the form is on.
    pub fn get_page_resources(&self) -> Option<&Rc<Dictionary>> {
        self.page_resources.as_ref()
    }

    /// `CPDF_PageObjectHolder::GetPageObjectCount`
    pub fn get_page_object_count(&self) -> usize {
        self.page_object_list.len()
    }

    /// `CPDF_PageObjectHolder::GetActivePageObjectCount`
    pub fn get_active_page_object_count(&self) -> usize {
        self.page_object_list
            .iter()
            .filter(|object| object.is_active())
            .count()
    }

    /// `CPDF_PageObjectHolder::GetPageObjectByIndex`
    pub fn get_page_object_by_index(&self, index: usize) -> Option<&Rc<PageObject>> {
        self.page_object_list.get(index)
    }

    /// `CPDF_PageObjectHolder::begin` and `end`: the objects in the order
    /// that they are drawn in.
    pub fn page_objects(&self) -> &[Rc<PageObject>] {
        &self.page_object_list
    }

    /// The objects, to change them. An object that someone else has a handle
    /// of cannot be changed: `Rc::get_mut` returns `None` for it.
    pub fn page_objects_mut(&mut self) -> &mut [Rc<PageObject>] {
        &mut self.page_object_list
    }

    /// `CPDF_PageObjectHolder::AppendPageObject`
    pub fn append_page_object(&mut self, object: PageObject) {
        self.page_object_list.push(Rc::new(object));
    }

    /// `CPDF_PageObjectHolder::GetBBox`: the visible box of a page. Empty
    /// for a form.
    pub fn get_bbox(&self) -> &FloatRect {
        &self.bbox
    }

    /// `CPDF_PageObjectHolder::GetTransparency`
    pub fn get_transparency(&self) -> &Transparency {
        &self.transparency
    }

    /// `CPDF_PageObjectHolder::BackgroundAlphaNeeded`: whether a blend mode
    /// is used that needs the background with its alpha.
    pub fn background_alpha_needed(&self) -> bool {
        self.background_alpha_needed
    }

    /// `CPDF_PageObjectHolder::SetBackgroundAlphaNeeded`
    pub fn set_background_alpha_needed(&mut self, needed: bool) {
        self.background_alpha_needed = needed;
    }

    /// `CPDF_PageObjectHolder::HasImageMask`
    pub fn has_image_mask(&self) -> bool {
        !self.mask_bounding_boxes.is_empty()
    }

    /// `CPDF_PageObjectHolder::GetMaskBoundingBoxes`: the boxes of the image
    /// masks.
    pub fn get_mask_bounding_boxes(&self) -> &[FloatRect] {
        &self.mask_bounding_boxes
    }

    /// `CPDF_PageObjectHolder::AddImageMaskBoundingBox`
    pub fn add_image_mask_bounding_box(&mut self, bbox: &FloatRect) {
        self.mask_bounding_boxes.push(*bbox);
    }

    /// `CPDF_PageObjectHolder::GetCTMAtBeginningOfStream`. `stream` is the
    /// index of a content stream or
    /// [`NO_CONTENT_STREAM`].
    pub fn get_ctm_at_beginning_of_stream(&self, stream: i32) -> Matrix {
        if stream == 0 {
            return Matrix::IDENTITY;
        }

        if stream == NO_CONTENT_STREAM {
            return self
                .all_ctms
                .last_key_value()
                .map_or(Matrix::IDENTITY, |(_, ctm)| *ctm);
        }

        // For all other cases, CTM at beginning of `stream` is the same value
        // as CTM at the end of the previous stream.
        self.get_ctm_at_end_of_stream(stream.saturating_sub(1))
    }

    /// `CPDF_PageObjectHolder::GetCTMAtEndOfStream`
    pub fn get_ctm_at_end_of_stream(&self, stream: i32) -> Matrix {
        self.all_ctms
            .range(stream..)
            .next()
            .or_else(|| self.all_ctms.last_key_value())
            .map_or(Matrix::IDENTITY, |(_, ctm)| *ctm)
    }

    /// `CPDF_PageObjectHolder::LoadTransparencyInfo`
    pub(crate) fn load_transparency_info(&mut self) {
        let Some(group) = self.dict.get_dict_for("Group") else {
            return;
        };

        if group.get_byte_string_for("S") != "Transparency" {
            return;
        }
        self.transparency.set_group();
        if group.get_integer_for("I") != 0 {
            self.transparency.set_isolated();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pathobject::PathObject;
    use crate::test_support::{dict, int, name, test_document};

    /// See https://crbug.com/852273
    #[test]
    fn graphics_data_as_key() {
        let min = f32::MIN_POSITIVE;
        let max = f32::MAX;
        let inf = f32::INFINITY;
        let nan = f32::NAN;
        let data = |fill_alpha, stroke_alpha, blend_type| GraphicsData {
            fill_alpha,
            stroke_alpha,
            blend_type,
        };

        // Verify self-comparisions.
        for c1 in [min, 1.0, 2.0, max, inf, nan] {
            for c2 in [min, 1.0, 2.0, max, inf, nan] {
                for c3 in [BlendMode::Multiply, BlendMode::Screen] {
                    assert!(data(c1, c2, c3) >= data(c1, c2, c3));
                }
            }
        }

        // Validate the documented sort order.
        let mut floats = [max, inf, nan, min];
        floats.sort_by(|a, b| {
            if fxsys_safe_lt(*a, *b) {
                Ordering::Less
            } else if fxsys_safe_lt(*b, *a) {
                Ordering::Greater
            } else {
                Ordering::Equal
            }
        });
        assert_eq!(floats[0], min);
        assert_eq!(floats[1], max);
        assert_eq!(floats[2], inf);
        assert!(floats[3].is_nan());

        let mut graphics_map = BTreeMap::new();

        // Insert in reverse index permuted order.
        let mut x = 0;
        for c3 in [BlendMode::Screen, BlendMode::Multiply] {
            for c2 in [nan, inf, max, 2.0, 1.0, min] {
                for c1 in [nan, inf, max, 2.0, 1.0, min] {
                    graphics_map.insert(data(c1, c2, c3), x);
                    x += 1;
                }
            }
        }
        assert_eq!(x, 72);
        assert_eq!(graphics_map.len(), 72);

        #[rustfmt::skip]
        let expected = [
            71, 35, 65, 29, 59, 23, 53, 17, 47, 11, 41, 5,
            70, 34, 64, 28, 58, 22, 52, 16, 46, 10, 40, 4,
            69, 33, 63, 27, 57, 21, 51, 15, 45, 9,  39, 3,
            68, 32, 62, 26, 56, 20, 50, 14, 44, 8,  38, 2,
            67, 31, 61, 25, 55, 19, 49, 13, 43, 7,  37, 1,
            66, 30, 60, 24, 54, 18, 48, 12, 42, 6,  36, 0,
        ];
        let values: Vec<_> = graphics_map.values().copied().collect();
        assert_eq!(values, expected);

        // Erase in forward index permuted order.
        for c3 in [BlendMode::Multiply, BlendMode::Screen] {
            for c2 in [min, 1.0, 2.0, max, inf, nan] {
                for c1 in [min, 1.0, 2.0, max, inf, nan] {
                    graphics_map.remove(&data(c1, c2, c3));
                }
            }
        }
        assert!(graphics_map.is_empty());
    }

    #[test]
    fn objects_and_ctms() {
        let doc = test_document();
        let mut holder = PageObjectHolder::new(&doc, dict(vec![]), None, None);
        assert_eq!(holder.get_ctm_at_beginning_of_stream(-1), Matrix::IDENTITY);
        assert_eq!(holder.get_ctm_at_end_of_stream(3), Matrix::IDENTITY);
        let ctm = |e| Matrix::new(1.0, 0.0, 0.0, 1.0, e, 0.0);
        holder.all_ctms = [(0, ctm(1.0)), (2, ctm(2.0))].into();
        assert_eq!(holder.get_ctm_at_beginning_of_stream(0), Matrix::IDENTITY);
        assert_eq!(holder.get_ctm_at_beginning_of_stream(1), ctm(1.0));
        assert_eq!(holder.get_ctm_at_beginning_of_stream(2), ctm(2.0));
        assert_eq!(holder.get_ctm_at_beginning_of_stream(-1), ctm(2.0));
        assert_eq!(holder.get_ctm_at_end_of_stream(9), ctm(2.0));

        holder.append_page_object(PageObject::Path(PathObject::new(0)));
        holder.append_page_object(PageObject::Path(PathObject::new(0)));
        Rc::get_mut(&mut holder.page_objects_mut()[0])
            .unwrap()
            .set_is_active(false);
        assert_eq!(holder.get_page_object_count(), 2);
        assert_eq!(holder.get_active_page_object_count(), 1);
        assert!(holder.get_page_object_by_index(2).is_none());
    }

    #[test]
    fn transparency() {
        let doc = test_document();
        let load = |group: Vec<(&str, parser::Object)>| {
            let dict = dict(vec![("Group", dict(group).into())]);
            let mut holder = PageObjectHolder::new(&doc, dict, None, None);
            holder.load_transparency_info();
            let transparency = holder.get_transparency();
            (transparency.is_group(), transparency.is_isolated())
        };
        assert_eq!(load(vec![]), (false, false));
        assert_eq!(load(vec![("I", int(1))]), (false, false));
        assert_eq!(load(vec![("S", name("Transparency"))]), (true, false));
        assert_eq!(
            load(vec![("S", name("Transparency")), ("I", int(1))]),
            (true, true)
        );
        // A boolean is not a number, but its integer is 1 or 0.
        assert_eq!(
            load(vec![
                ("S", name("Transparency")),
                ("I", parser::Boolean::new(true).into())
            ]),
            (true, true)
        );
    }
}
