// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfdoc/cpdf_link.cpp, cpdf_link.h, and what
// fpdfsdk/fpdf_doc.cpp and cpdfsdk_helpers.cpp do with a link annotation
// (FPDFLink_Enumerate, FPDFLink_CountQuadPoints, FPDFLink_GetQuadPoints)

//! Link annotations.

use std::rc::Rc;

use fxcrt::{FloatRect, PointF};
use parser::{Array, Dictionary, Document, to_dictionary};

use crate::action::Action;
use crate::dest::Dest;

/// `FS_QUADPOINTSF`: the four corners of a quadrilateral of /QuadPoints, in
/// the order of the file.
pub type QuadPoints = [PointF; 4];

/// `CPDF_Link`: a link annotation, which is a dictionary.
///
/// PDFium has a link without a dictionary for "no link"; here that is an
/// `Option<Link>`.
#[derive(Debug, Clone)]
pub struct Link {
    dict: Rc<Dictionary>,
}

impl Link {
    /// `CPDF_Link(RetainPtr<CPDF_Dictionary> dict)`
    pub fn new(dict: Rc<Dictionary>) -> Self {
        Link { dict }
    }

    /// `CPDF_Link::GetMutableDict`
    pub fn get_dict(&self) -> &Rc<Dictionary> {
        &self.dict
    }

    /// `CPDF_Link::GetRect`: the rectangle (/Rect) as the file has it, which
    /// need not be normalized.
    pub fn get_rect(&self) -> FloatRect {
        self.dict.get_rect_for("Rect")
    }

    /// `CPDF_Link::GetDest`: the destination of the link (/Dest). A link may
    /// have an action instead, see [`get_action`](Self::get_action).
    pub fn get_dest(&self, doc: &Document) -> Dest {
        Dest::create(doc, self.dict.get_direct_object_for("Dest"))
    }

    /// `CPDF_Link::GetAction`: the action of the link (/A).
    pub fn get_action(&self) -> Action {
        Action::new(self.dict.get_dict_for("A"))
    }

    /// `FPDFLink_Enumerate`: the next link annotation of a page, from the
    /// element `start_pos` of its /Annots on. `start_pos` is moved past the
    /// link found, so that calling this until it returns `None` gives the
    /// links of the page in the order of the file.
    pub fn enumerate(page_dict: &Dictionary, start_pos: &mut usize) -> Option<Link> {
        let annots = page_dict.get_array_for("Annots")?;
        for i in *start_pos..annots.size() {
            let Some(dict) = to_dictionary(annots.get_direct_object_at(i)) else {
                continue;
            };
            if dict.get_byte_string_for("Subtype") == "Link" {
                *start_pos = i + 1;
                return Some(Link::new(dict));
            }
        }
        None
    }

    /// `GetQuadPointsArrayFromDictionary`: the /QuadPoints of the link.
    pub fn get_quad_points_array(&self) -> Option<Rc<Array>> {
        self.dict.get_array_for("QuadPoints")
    }

    /// `FPDFLink_CountQuadPoints`: the number of quadrilaterals of the link.
    pub fn count_quad_points(&self) -> usize {
        self.get_quad_points_array()
            .map_or(0, |array| array.size() / 8)
    }

    /// `FPDFLink_GetQuadPoints` (`GetQuadPointsAtIndex`): a quadrilateral of
    /// the link.
    pub fn get_quad_points(&self, quad_index: usize) -> Option<QuadPoints> {
        let array = self.get_quad_points_array()?;
        // `IsValidQuadPointsIndex`
        if quad_index >= array.size() / 8 {
            return None;
        }

        let quad_index = quad_index * 8;
        let point = |i: usize| {
            PointF::new(
                array.get_float_at(quad_index + 2 * i),
                array.get_float_at(quad_index + 2 * i + 1),
            )
        };
        Some([point(0), point(1), point(2), point(3)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::ActionType;
    use parser::{Name, Number, PdfString};

    fn link_dict() -> Rc<Dictionary> {
        let dict = Dictionary::new();
        dict.set_for("Subtype", Name::new("Link"));
        dict
    }

    #[test]
    fn rect_dest_action() {
        let doc = Document::new(None, None);
        let dict = link_dict();
        let link = Link::new(Rc::clone(&dict));
        assert_eq!(link.get_rect(), FloatRect::default());
        assert!(link.get_dest(&doc).get_array().is_none());
        assert!(!link.get_action().has_dict());

        // The rectangle is not normalized.
        dict.set_rect_for("Rect", &FloatRect::new(30.0, 40.0, 10.0, 20.0));
        assert_eq!(link.get_rect(), FloatRect::new(30.0, 40.0, 10.0, 20.0));

        let dest = Array::new();
        dest.append(Number::new_int(5));
        dict.set_for("Dest", dest);
        assert_eq!(link.get_dest(&doc).get_dest_page_index(&doc), 5);

        let action = Dictionary::new();
        action.set_for("S", Name::new("URI"));
        action.set_for("URI", PdfString::new("http://example.com".into()));
        dict.set_for("A", action);
        assert_eq!(link.get_action().get_type(), ActionType::Uri);
    }

    #[test]
    fn enumerate() {
        let page = Dictionary::new();
        let mut pos = 0;
        assert!(Link::enumerate(&page, &mut pos).is_none());

        let annots = Array::new();
        let first = link_dict();
        let second = link_dict();
        let text = Dictionary::new();
        text.set_for("Subtype", Name::new("Text"));
        annots.append(&text);
        annots.append(&first);
        annots.append(Number::new_int(3));
        annots.append(&second);
        page.set_for("Annots", annots);

        let link = Link::enumerate(&page, &mut pos).unwrap();
        assert!(Rc::ptr_eq(link.get_dict(), &first));
        assert_eq!(pos, 2);
        let link = Link::enumerate(&page, &mut pos).unwrap();
        assert!(Rc::ptr_eq(link.get_dict(), &second));
        assert_eq!(pos, 4);
        assert!(Link::enumerate(&page, &mut pos).is_none());
        assert_eq!(pos, 4);
    }

    #[test]
    fn quad_points() {
        let dict = link_dict();
        let link = Link::new(Rc::clone(&dict));
        assert_eq!(link.count_quad_points(), 0);
        assert!(link.get_quad_points(0).is_none());

        let array = Array::new();
        for value in 0..19 {
            array.append(Number::new_int(value));
        }
        dict.set_for("QuadPoints", array);
        assert_eq!(link.count_quad_points(), 2);
        assert_eq!(
            link.get_quad_points(1),
            Some([
                PointF::new(8.0, 9.0),
                PointF::new(10.0, 11.0),
                PointF::new(12.0, 13.0),
                PointF::new(14.0, 15.0),
            ])
        );
        assert!(link.get_quad_points(2).is_none());
    }
}
