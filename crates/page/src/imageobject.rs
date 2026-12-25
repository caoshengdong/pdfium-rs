// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_imageobject.cpp, cpdf_imageobject.h

//! `CPDF_ImageObject`: an image that is drawn.

use std::rc::Rc;

use fxcrt::{FloatRect, Matrix};
use fxge::dib::{DIBBase, DIBitmap};

use crate::image::Image;
use crate::pageobject::{PageObjectBase, impl_page_object};

/// `CPDF_ImageObject`
#[derive(Debug)]
pub struct ImageObject {
    base: PageObjectBase,
    matrix: Matrix,
    image: Option<Rc<Image>>,
}

impl_page_object!(ImageObject);

impl Drop for ImageObject {
    /// `~CPDF_ImageObject`
    fn drop(&mut self) {
        self.maybe_purge_cache();
    }
}

impl ImageObject {
    /// `CPDF_ImageObject(int32_t content_stream)`
    pub fn new(content_stream: i32) -> Self {
        ImageObject {
            base: PageObjectBase::new(content_stream),
            matrix: Matrix::IDENTITY,
            image: None,
        }
    }

    /// `CPDF_ImageObject::Transform`
    pub fn transform(&mut self, matrix: &Matrix) {
        self.matrix.concat(matrix);
        self.calc_bounding_box();
        self.set_dirty(true);
    }

    /// `CPDF_ImageObject::CalcBoundingBox`
    pub fn calc_bounding_box(&mut self) {
        const RECT: FloatRect = FloatRect {
            left: 0.0,
            bottom: 0.0,
            right: 1.0,
            top: 1.0,
        };
        self.set_original_rect(&RECT);
        let rect = self.matrix.transform_rect(&RECT);
        self.set_rect(&rect);
    }

    /// `CPDF_ImageObject::SetImage`
    pub fn set_image(&mut self, image: Option<Rc<Image>>) {
        self.maybe_purge_cache();
        self.image = image;
    }

    /// `CPDF_ImageObject::GetImage`. An object of a page always has one.
    pub fn get_image(&self) -> Option<&Rc<Image>> {
        self.image.as_ref()
    }

    /// `CPDF_ImageObject::GetIndependentBitmap`: the image without its mask,
    /// as a bitmap in memory. `None` if it cannot be decoded.
    pub fn get_independent_bitmap(&self) -> Option<DIBitmap> {
        let dib = self.image.as_ref()?.load_dib_base().ok()?;
        let dib: &dyn DIBBase = &*dib;
        dib.realize()
    }

    /// `CPDF_ImageObject::SetInitialImageMatrix`
    pub fn set_initial_image_matrix(&mut self, matrix: &Matrix) {
        self.initialize_original_matrix(matrix);
        self.set_image_matrix(matrix);
    }

    /// `CPDF_ImageObject::SetImageMatrix`
    pub fn set_image_matrix(&mut self, matrix: &Matrix) {
        self.matrix = *matrix;
        self.calc_bounding_box();
    }

    /// `CPDF_ImageObject::matrix`: what maps the unit square to the image.
    pub fn matrix(&self) -> &Matrix {
        &self.matrix
    }

    /// `CPDF_ImageObject::MaybePurgeCache`: lets the document forget an
    /// image that nothing shows any more.
    fn maybe_purge_cache(&mut self) {
        let Some(image) = &self.image else {
            return;
        };
        let objnum = image.get_stream().get_obj_num();
        if objnum == 0 {
            return;
        }

        let Some(doc) = image.get_document() else {
            return;
        };

        self.image = None; // Clear my reference before asking the cache.
        doc.maybe_purge_image(objnum);
    }
}

#[cfg(test)]
mod tests {
    // PDFium has no unit test for this file.
    use super::*;
    use crate::docpagedata::DocPageData;
    use crate::test_support::{int, name, stream, test_document};

    #[test]
    fn image_and_cache() {
        let doc = test_document();
        let page_data = DocPageData::from_document(&doc).unwrap();
        let objnum = doc.add_indirect_object(stream(
            b"\x10\x20",
            vec![
                ("Width", int(2)),
                ("Height", int(1)),
                ("BitsPerComponent", int(8)),
                ("ColorSpace", name("DeviceGray")),
            ],
        ));
        let mut object = ImageObject::new(0);
        object.set_image(page_data.get_image(objnum));
        object.set_initial_image_matrix(&Matrix::new(20.0, 0.0, 0.0, 10.0, 1.0, 2.0));
        assert_eq!(*object.get_rect(), FloatRect::new(1.0, 2.0, 21.0, 12.0));
        assert_eq!(object.original_matrix(), object.matrix());
        object.transform(&Matrix::new(1.0, 0.0, 0.0, 1.0, 1.0, 0.0));
        assert_ne!(object.original_matrix(), object.matrix());
        let bitmap = object.get_independent_bitmap().unwrap();
        assert_eq!((bitmap.width(), bitmap.height()), (2, 1));

        // The cache forgets the image with the last object that shows it.
        let weak = Rc::downgrade(object.get_image().unwrap());
        let mut second = ImageObject::new(0);
        second.set_image(page_data.get_image(objnum));
        drop(object);
        assert!(weak.upgrade().is_some());
        drop(second);
        assert!(weak.upgrade().is_none());
    }
}
