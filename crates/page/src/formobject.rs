// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_formobject.cpp, cpdf_formobject.h

//! `CPDF_FormObject`: a form XObject that is drawn.

use std::rc::Rc;

use fxcrt::Matrix;

use crate::form::Form;
use crate::pageobject::{PageObjectBase, impl_page_object};

/// `CPDF_FormObject`. Each has a form of its own, parsed with the graphics
/// state it is drawn in.
#[derive(Debug)]
pub struct FormObject {
    base: PageObjectBase,
    form: Rc<Form>,
    form_matrix: Matrix,
}

impl_page_object!(FormObject);

impl FormObject {
    /// `CPDF_FormObject(int32_t content_stream, std::unique_ptr<CPDF_Form>
    /// pForm, const CFX_Matrix& matrix)`
    pub fn new(content_stream: i32, form: Rc<Form>, matrix: &Matrix) -> Self {
        FormObject {
            base: PageObjectBase::new(content_stream),
            form,
            form_matrix: *matrix,
        }
    }

    /// `CPDF_FormObject::Transform`
    pub fn transform(&mut self, matrix: &Matrix) {
        self.form_matrix.concat(matrix);
        self.calc_bounding_box();
        self.set_dirty(true);
    }

    /// `CPDF_FormObject::CalcBoundingBox`: the box of the objects of the
    /// form. The form's /BBox is not looked at.
    pub fn calc_bounding_box(&mut self) {
        let rect = self
            .form_matrix
            .transform_rect(&self.form.calc_bounding_box());
        self.set_rect(&rect);
    }

    /// `CPDF_FormObject::form`
    pub fn form(&self) -> &Rc<Form> {
        &self.form
    }

    /// `CPDF_FormObject::form_matrix`: from the space of the form's objects,
    /// which has the /Matrix of the form in it, to that of this object.
    pub fn form_matrix(&self) -> &Matrix {
        &self.form_matrix
    }

    /// `CPDF_FormObject::SetFormMatrix`
    pub fn set_form_matrix(&mut self, matrix: &Matrix) {
        self.form_matrix = *matrix;
        self.calc_bounding_box();
    }
}
