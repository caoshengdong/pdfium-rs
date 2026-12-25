// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_page.cpp, cpdf_page.h, ipdf_page.h

//! `CPDF_Page`: a page of the document with its objects.
//!
//! ```no_run
//! use std::rc::Rc;
//! use fpdf_page::page::Page;
//! # fn f(doc: Rc<parser::Document>) -> Option<()> {
//! let mut page = Page::load(&doc, 0)?;
//! page.parse_content();
//! let page = Rc::new(page);
//! for object in page.page_objects() {
//!     println!("{:?} {:?}", object.get_type(), object.get_rect());
//! }
//! # Some(())
//! # }
//! ```
//!
//! Left out are `View`, through which the form filler is told that a page
//! goes, and the render context, which the public API of PDFium parks here
//! between two calls of progressive rendering.

use std::fmt;
use std::ops::{Deref, DerefMut};
use std::rc::Rc;

use fxcrt::{FloatRect, Matrix, PointF, Rect, SizeF};
use parser::{Array, Dictionary, Document, Name, Object, get_page_attr};

use crate::contentparser;
use crate::pageimagecache::PageImageCache;
use crate::pageobjectholder::{PageObjectHolder, ParseState};

/// `CPDF_Page`. It dereferences to its [`PageObjectHolder`].
///
/// A page keeps its document alive, as the public API of PDFium asks its
/// users to do.
pub struct Page {
    holder: PageObjectHolder,
    page_size: SizeF,
    page_matrix: Matrix,
    pdf_document: Rc<Document>,
    page_image_cache: PageImageCache,
}

impl fmt::Debug for Page {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Page")
            .field("page_size", &self.page_size)
            .field("page_matrix", &self.page_matrix)
            .field("holder", &self.holder)
            .finish_non_exhaustive()
    }
}

impl Deref for Page {
    type Target = PageObjectHolder;
    fn deref(&self) -> &PageObjectHolder {
        &self.holder
    }
}

impl DerefMut for Page {
    fn deref_mut(&mut self) -> &mut PageObjectHolder {
        &mut self.holder
    }
}

impl Page {
    /// What `FPDF_LoadPage` does before it parses the content: the page with
    /// this index. `None` if there is none, or if its dictionary is not that
    /// of a page.
    pub fn load(doc: &Rc<Document>, page_index: i32) -> Option<Page> {
        if page_index < 0 || page_index >= doc.get_page_count() {
            return None;
        }
        Page::new(doc, doc.get_page_dictionary(page_index)?)
    }

    /// `CPDF_Page(CPDF_Document* document, RetainPtr<CPDF_Dictionary>
    /// pPageDict)`, with `AddPageImageCache`. `None` for a dictionary that
    /// is not [valid](Self::is_valid_page_dict_loose), which PDFium `CHECK`s.
    /// A /Type that is missing is added to the dictionary.
    pub fn new(doc: &Rc<Document>, page_dict: Rc<Dictionary>) -> Option<Page> {
        if !Self::is_valid_page_dict_loose(Some(&page_dict)) {
            return None;
        }
        if !page_dict.key_exist("Type") {
            page_dict.set_for("Type", Name::new("Page"));
        }

        let resources =
            get_page_attr(&page_dict, "Resources").and_then(|resources| resources.get_dict());
        let mut page = Page {
            holder: PageObjectHolder::new(doc, page_dict, resources.clone(), resources),
            page_size: SizeF::new(100.0, 100.0),
            page_matrix: Matrix::IDENTITY,
            pdf_document: Rc::clone(doc),
            page_image_cache: PageImageCache::new(doc),
        };
        page.update_dimensions();
        page.holder.transparency.set_isolated();
        page.holder.load_transparency_info();
        Some(page)
    }

    /// `CPDF_Page::IsValidPageDict`: ensures `page_dict` is there and has a
    /// /Type key with name value /Page.
    pub fn is_valid_page_dict(page_dict: Option<&Dictionary>) -> bool {
        Self::is_valid_page_dict_loose(page_dict)
            && page_dict.is_some_and(|dict| dict.key_exist("Type"))
    }

    /// `CPDF_Page::IsValidPageDictLoose`: like
    /// [`is_valid_page_dict`](Self::is_valid_page_dict), but allows the
    /// /Type key to be missing.
    pub fn is_valid_page_dict_loose(page_dict: Option<&Dictionary>) -> bool {
        let Some(page_dict) = page_dict else {
            return false;
        };
        let Some(page_type) = page_dict.get_object_for("Type") else {
            return true;
        };
        page_type
            .get_direct()
            .is_some_and(|name| name.is_name() && name.get_string() == "Page")
    }

    /// `CPDF_Page::GetDocument`
    pub fn get_document(&self) -> &Rc<Document> {
        &self.pdf_document
    }

    /// `CPDF_Page::GetPageWidth`: the width of the page as it is shown, with
    /// its rotation applied, in points.
    pub fn get_page_width(&self) -> f32 {
        self.page_size.width
    }

    /// `CPDF_Page::GetPageHeight`
    pub fn get_page_height(&self) -> f32 {
        self.page_size.height
    }

    /// `CPDF_Page::ParseContent`
    pub fn parse_content(&mut self) {
        if self.get_parse_state() == ParseState::NotParsed {
            contentparser::parse_page(&mut self.holder);
        }
    }

    /// `CPDF_Page::GetPageSize`
    pub fn get_page_size(&self) -> SizeF {
        self.page_size
    }

    /// `CPDF_Page::GetPageMatrix`: what moves the visible box to the origin
    /// and turns it by the rotation of the page.
    pub fn get_page_matrix(&self) -> &Matrix {
        &self.page_matrix
    }

    /// `CPDF_Page::GetPageAttr`: an attribute of the page or of the page
    /// tree nodes above it.
    fn get_page_attr(&self, name: &str) -> Option<Object> {
        get_page_attr(self.get_dict(), name)
    }

    /// `CPDF_Page::GetBox`: a box of the page, such as /MediaBox. Empty if
    /// it is missing.
    pub fn get_box(&self, name: &str) -> FloatRect {
        let Some(array) = self
            .get_page_attr(name)
            .and_then(|array| array.as_array().cloned())
        else {
            return FloatRect::default();
        };
        let mut rect = array.get_rect();
        rect.normalize();
        rect
    }

    /// `CPDF_Page::DeviceToPage`
    pub fn device_to_page(&self, rect: &Rect, rotation: i32, device_point: PointF) -> PointF {
        self.get_display_matrix_for_rect(rect, rotation)
            .get_inverse()
            .transform(device_point)
    }

    /// `CPDF_Page::PageToDevice`
    pub fn page_to_device(&self, rect: &Rect, rotation: i32, page_point: PointF) -> PointF {
        self.get_display_matrix_for_rect(rect, rotation)
            .transform(page_point)
    }

    /// `CPDF_Page::GetDisplayMatrixForRect`: the matrix that draws the page
    /// into a rectangle of a bitmap, turned by `rotation` quarters more than
    /// the page says.
    pub fn get_display_matrix_for_rect(&self, rect: &Rect, rotation: i32) -> Matrix {
        self.get_display_matrix_for_float_rect(&FloatRect::from_rect(rect), rotation)
    }

    /// `CPDF_Page::GetDisplayMatrixForFloatRect`
    fn get_display_matrix_for_float_rect(&self, rect: &FloatRect, rotation: i32) -> Matrix {
        if self.page_size.width == 0.0 || self.page_size.height == 0.0 {
            return Matrix::IDENTITY;
        }

        // This code implicitly inverts the y-axis to account for page
        // coordinates pointing up and bitmap coordinates pointing down.
        // (x0, y0) is the base point, (x1, y1) is that point translated on y
        // and (x2, y2) is the point translated on x. On rotation = 0, y0 is
        // rect.top and the translation to get y1 is performed as negative.
        // This results in the desired transformation.
        let (x0, y0, x1, y1, x2, y2) = match rotation % 4 {
            0 => (
                rect.left,
                rect.top,
                rect.left,
                rect.bottom,
                rect.right,
                rect.top,
            ),
            1 => (
                rect.left,
                rect.bottom,
                rect.right,
                rect.bottom,
                rect.left,
                rect.top,
            ),
            2 => (
                rect.right,
                rect.bottom,
                rect.right,
                rect.top,
                rect.left,
                rect.bottom,
            ),
            3 => (
                rect.right,
                rect.top,
                rect.left,
                rect.top,
                rect.right,
                rect.bottom,
            ),
            // Handing this with `rotation += 4` breaks public API
            // compatibility. So just return early here without doing all the
            // matrix calculations below.
            _ => return Matrix::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
        };
        let matrix = Matrix::new(
            (x2 - x0) / self.page_size.width,
            (y2 - y0) / self.page_size.width,
            (x1 - x0) / self.page_size.height,
            (y1 - y0) / self.page_size.height,
            x0,
            y0,
        );
        self.page_matrix * matrix
    }

    /// `CPDF_Page::GetDisplayMatrix`: the matrix that draws the page into a
    /// bitmap of its own size.
    pub fn get_display_matrix(&self) -> Matrix {
        let rect = FloatRect::new(0.0, 0.0, self.get_page_width(), self.get_page_height());
        self.get_display_matrix_for_float_rect(&rect, 0)
    }

    /// `CPDF_Page::GetPageRotation`: the rotation of the page in quarters,
    /// clockwise.
    pub fn get_page_rotation(&self) -> i32 {
        let rotation = self
            .get_page_attr("Rotate")
            .map_or(0, |rotate| (rotate.get_integer() / 90) % 4);
        if rotation < 0 { rotation + 4 } else { rotation }
    }

    /// `CPDF_Page::GetAnnotsArray`
    pub fn get_annots_array(&self) -> Option<Rc<Array>> {
        self.get_dict().get_array_for("Annots")
    }

    /// `CPDF_Page::GetPageImageCache`. A page always has one here.
    pub fn get_page_image_cache(&self) -> &PageImageCache {
        &self.page_image_cache
    }

    /// `CPDF_Page::UpdateDimensions`: works out the boxes, the size and the
    /// matrix from the dictionary.
    pub fn update_dimensions(&mut self) {
        let mut mediabox = self.get_box("MediaBox");
        if mediabox.is_empty() {
            mediabox = FloatRect::new(0.0, 0.0, 612.0, 792.0);
        }

        let mut bbox = self.get_box("CropBox");
        if bbox.is_empty() {
            bbox = mediabox;
        } else {
            bbox.intersect(&mediabox);
        }
        self.holder.bbox = bbox;

        let size = SizeF::new(bbox.width(), bbox.height());
        let rotated_size = SizeF::new(size.height, size.width);
        (self.page_size, self.page_matrix) = match self.get_page_rotation() {
            1 => (
                rotated_size,
                Matrix::new(0.0, -1.0, 1.0, 0.0, -bbox.bottom, bbox.right),
            ),
            2 => (
                size,
                Matrix::new(-1.0, 0.0, 0.0, -1.0, bbox.right, bbox.top),
            ),
            3 => (
                rotated_size,
                Matrix::new(0.0, 1.0, -1.0, 0.0, bbox.top, -bbox.left),
            ),
            _ => (
                size,
                Matrix::new(1.0, 0.0, 0.0, 1.0, -bbox.left, -bbox.bottom),
            ),
        };
    }
}

#[cfg(test)]
mod tests {
    use parser::{Null, PdfString, Reference};

    use super::*;
    use crate::test_support::{dict, int, name, nums, test_document};

    fn valid(page_dict: &Rc<Dictionary>) -> bool {
        Page::is_valid_page_dict(Some(page_dict))
    }

    fn valid_loose(page_dict: &Rc<Dictionary>) -> bool {
        Page::is_valid_page_dict_loose(Some(page_dict))
    }

    #[test]
    fn is_valid_page_dict() {
        assert!(!Page::is_valid_page_dict(None));
        assert!(valid(&dict(vec![("Type", name("Page"))])));
    }

    #[test]
    fn is_valid_page_dict_wrong_types() {
        let page_dict = dict(vec![]);
        assert!(!valid(&page_dict));

        page_dict.set_for("Type", Name::new("Font"));
        assert!(!valid(&page_dict));

        page_dict.set_for("Type", PdfString::new("Page".into()));
        assert!(!valid(&page_dict));

        page_dict.set_for("Type", Null::new());
        assert!(!valid(&page_dict));
    }

    #[test]
    fn is_valid_page_dict_reference() {
        let doc = test_document();
        let page_dict = dict(vec![]);
        doc.add_indirect_object(page_dict.clone());
        let set_type = |object: Object| {
            let objnum = doc.add_indirect_object(object);
            page_dict.set_for("Type", Reference::new(Some(doc.holder()), objnum));
        };
        set_type(name("Page"));
        assert!(valid(&page_dict));

        set_type(name("Pages"));
        assert!(!valid(&page_dict));

        set_type(Null::new().into());
        assert!(!valid(&page_dict));
    }

    #[test]
    fn is_valid_page_dict_loose() {
        assert!(!Page::is_valid_page_dict_loose(None));

        let page_dict = dict(vec![]);
        assert!(valid_loose(&page_dict));

        page_dict.set_for("Type", Name::new("Page"));
        assert!(valid_loose(&page_dict));
    }

    #[test]
    fn is_valid_page_dict_loose_wrong_types() {
        let page_dict = dict(vec![("Type", name("Font"))]);
        assert!(!valid_loose(&page_dict));

        page_dict.set_for("Type", PdfString::new("Page".into()));
        assert!(!valid_loose(&page_dict));

        page_dict.set_for("Type", Null::new());
        assert!(!valid_loose(&page_dict));
    }

    #[test]
    fn is_valid_page_dict_loose_reference() {
        let doc = test_document();
        let page_dict = dict(vec![]);
        doc.add_indirect_object(page_dict.clone());
        let set_type = |object: Object| {
            let objnum = doc.add_indirect_object(object);
            page_dict.set_for("Type", Reference::new(Some(doc.holder()), objnum));
        };
        set_type(name("Page"));
        assert!(valid_loose(&page_dict));

        set_type(name("Pages"));
        assert!(!valid_loose(&page_dict));

        set_type(Null::new().into());
        assert!(!valid_loose(&page_dict));
    }

    #[test]
    fn dimensions() {
        let doc = test_document();
        let page = |entries| Page::new(&doc, dict(entries)).unwrap();
        // Without boxes.
        let letter = page(vec![]);
        assert_eq!(letter.get_page_size(), SizeF::new(612.0, 792.0));
        assert!(letter.get_dict().key_exist("Type"));
        assert!(letter.get_transparency().is_isolated());
        assert!(!letter.get_transparency().is_group());
        assert_eq!(
            letter.get_display_matrix(),
            Matrix::new(1.0, 0.0, 0.0, -1.0, 0.0, 792.0)
        );
        assert!(Page::new(&doc, dict(vec![("Type", name("Pages"))])).is_none());

        // /MediaBox and /Rotate from above.
        let parent = dict(vec![
            ("MediaBox", nums(&[300.0, 200.0, 0.0, 0.0])),
            ("Rotate", int(-270)),
        ]);
        let rotated = page(vec![
            ("Parent", parent.into()),
            ("CropBox", nums(&[10.0, 20.0, 110.0, 400.0])),
        ]);
        assert_eq!(rotated.get_page_rotation(), 1);
        assert_eq!(
            *rotated.get_bbox(),
            FloatRect::new(10.0, 20.0, 110.0, 200.0)
        );
        assert_eq!(rotated.get_page_size(), SizeF::new(180.0, 100.0));
        // The lower left corner is at the upper left.
        let rect = Rect::new(0, 0, 360, 200);
        assert_eq!(
            rotated.page_to_device(&rect, 0, PointF::new(10.0, 20.0)),
            PointF::new(0.0, 0.0)
        );
        assert_eq!(
            rotated.device_to_page(&rect, 0, PointF::new(360.0, 200.0)),
            PointF::new(110.0, 200.0)
        );
        // Another half turn.
        assert_eq!(
            rotated.page_to_device(&rect, 2, PointF::new(10.0, 20.0)),
            PointF::new(360.0, 200.0)
        );
        assert_eq!(
            rotated.get_display_matrix_for_rect(&rect, -1),
            Matrix::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0)
        );

        // A crop box outside of the media box leaves nothing.
        let empty = page(vec![
            ("MediaBox", nums(&[0.0, 0.0, 10.0, 10.0])),
            ("CropBox", nums(&[20.0, 20.0, 30.0, 30.0])),
        ]);
        assert_eq!(empty.get_page_size(), SizeF::new(0.0, 0.0));
        assert_eq!(empty.get_display_matrix(), Matrix::IDENTITY);
    }
}
