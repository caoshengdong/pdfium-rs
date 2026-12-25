// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_shadingobject.cpp, cpdf_shadingobject.h

//! `CPDF_ShadingObject`: a shading that fills the clip, from the `sh`
//! operator.

use std::rc::Rc;

use fxcrt::Matrix;

use crate::pageobject::{PageObjectBase, impl_page_object};
use crate::shadingpattern::ShadingPattern;

/// `CPDF_ShadingObject`
#[derive(Debug)]
pub struct ShadingObject {
    base: PageObjectBase,
    shading: Rc<ShadingPattern>,
    matrix: Matrix,
}

impl_page_object!(ShadingObject);

impl ShadingObject {
    /// `CPDF_ShadingObject(int32_t content_stream,
    /// RetainPtr<CPDF_ShadingPattern> pattern, const CFX_Matrix& matrix)`
    pub fn new(content_stream: i32, pattern: Rc<ShadingPattern>, matrix: &Matrix) -> Self {
        ShadingObject {
            base: PageObjectBase::new(content_stream),
            shading: pattern,
            matrix: *matrix,
        }
    }

    /// `CPDF_ShadingObject::Transform`
    pub fn transform(&mut self, matrix: &Matrix) {
        let has_clip = self.clip_path().has_ref();
        if has_clip {
            self.mutable_clip_path().transform(matrix);
        }

        self.matrix.concat(matrix);
        if has_clip {
            self.calc_bounding_box();
        } else {
            let rect = matrix.transform_rect(self.get_rect());
            self.set_rect(&rect);
        }
        self.set_dirty(true);
    }

    /// `CPDF_ShadingObject::CalcBoundingBox`
    pub fn calc_bounding_box(&mut self) {
        if !self.clip_path().has_ref() {
            return;
        }
        let rect = self.clip_path().get_clip_box();
        self.set_rect(&rect);
    }

    /// `CPDF_ShadingObject::pattern`
    pub fn pattern(&self) -> &Rc<ShadingPattern> {
        &self.shading
    }

    /// `CPDF_ShadingObject::matrix`
    pub fn matrix(&self) -> &Matrix {
        &self.matrix
    }
}
