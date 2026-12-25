// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_pathobject.cpp, cpdf_pathobject.h

//! `CPDF_PathObject`: a path that is filled, stroked or both.

use fxcrt::{FloatRect, Matrix};
use fxge::fill_render_options::FillType;

use crate::pageobject::{PageObjectBase, impl_page_object};
use crate::path::Path;

/// `CPDF_PathObject`
#[derive(Debug, Clone)]
pub struct PathObject {
    base: PageObjectBase,
    stroke: bool,
    fill_type: FillType,
    path: Path,
    matrix: Matrix,
}

impl_page_object!(PathObject);

impl PathObject {
    /// `CPDF_PathObject(int32_t content_stream)`
    pub fn new(content_stream: i32) -> Self {
        PathObject {
            base: PageObjectBase::new(content_stream),
            stroke: false,
            fill_type: FillType::NoFill,
            path: Path::new(),
            matrix: Matrix::IDENTITY,
        }
    }

    /// `CPDF_PathObject::Transform`
    pub fn transform(&mut self, matrix: &Matrix) {
        self.matrix.concat(matrix);
        self.calc_bounding_box();
        self.set_dirty(true);
    }

    /// `CPDF_PathObject::CalcBoundingBox`
    pub fn calc_bounding_box(&mut self) {
        if !self.path.has_ref() {
            return;
        }
        let width = self.graph_state().line_width();
        let rect: FloatRect = if self.stroke && width != 0.0 {
            self.path
                .get_bounding_box_for_stroke_path(width, self.graph_state().miter_limit())
        } else {
            self.path.get_bounding_box()
        };
        let mut rect = self.matrix.transform_rect(&rect);

        if width == 0.0 && self.stroke {
            rect.inflate(0.5, 0.5);
        }
        self.set_rect(&rect);
    }

    /// `CPDF_PathObject::stroke`
    pub fn stroke(&self) -> bool {
        self.stroke
    }

    /// `CPDF_PathObject::set_stroke`
    pub fn set_stroke(&mut self, stroke: bool) {
        self.stroke = stroke;
    }

    /// `CPDF_PathObject::filltype`. PDFium also has a function for each
    /// value, such as `has_no_filltype`.
    pub fn filltype(&self) -> FillType {
        self.fill_type
    }

    /// `CPDF_PathObject::set_filltype`
    pub fn set_filltype(&mut self, fill_type: FillType) {
        self.fill_type = fill_type;
    }

    /// `CPDF_PathObject::path`: the path before [`matrix`](Self::matrix) is
    /// applied.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// `CPDF_PathObject::path`
    pub fn mutable_path(&mut self) -> &mut Path {
        &mut self.path
    }

    /// `CPDF_PathObject::matrix`
    pub fn matrix(&self) -> &Matrix {
        &self.matrix
    }

    /// `CPDF_PathObject::SetPathMatrix`
    pub fn set_path_matrix(&mut self, matrix: &Matrix) {
        self.matrix = *matrix;
        self.calc_bounding_box();
    }
}

#[cfg(test)]
mod tests {
    // PDFium has no unit test for this file.
    use super::*;

    #[test]
    fn bounding_box() {
        let mut object = PathObject::new(0);
        object.set_path_matrix(&Matrix::IDENTITY);
        assert_eq!(*object.get_rect(), FloatRect::default());
        object.mutable_path().append_rect(0.0, 0.0, 10.0, 10.0);
        object.set_filltype(FillType::Winding);
        object.transform(&Matrix::new(2.0, 0.0, 0.0, 1.0, 5.0, 0.0));
        assert_eq!(*object.get_rect(), FloatRect::new(5.0, 0.0, 25.0, 10.0));
        assert!(object.is_dirty());
        // The thinnest line there is.
        object.set_stroke(true);
        object.mutable_graph_state().set_line_width(0.0);
        object.calc_bounding_box();
        assert_eq!(*object.get_rect(), FloatRect::new(4.5, -0.5, 25.5, 10.5));
    }
}
