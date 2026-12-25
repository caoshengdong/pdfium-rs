// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_pattern.cpp, cpdf_pattern.h

//! Patterns: what tiling and shading patterns have in common.
//!
//! PDFium has the base class `CPDF_Pattern` and its two subclasses. Here a
//! [`Pattern`] is a handle to one of the two, as an
//! [`Object`] is to a PDF object: cloning it is what
//! copying a `RetainPtr<CPDF_Pattern>` is. The members of the base class are
//! a [`PatternBase`] in each.

use std::rc::{Rc, Weak};

use fxcrt::Matrix;
use parser::{Document, Object};

use crate::shadingpattern::ShadingPattern;
use crate::tilingpattern::TilingPattern;

/// `CPDF_Pattern::PatternType`. Values used in PDFs. Do not change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternType {
    Tiling = 1,
    Shading = 2,
}

/// The members of `CPDF_Pattern`.
#[derive(Debug)]
pub struct PatternBase {
    document: Weak<Document>,
    pattern_obj: Object,
    pattern_to_form: Matrix,
    parent_matrix: Matrix,
}

impl PatternBase {
    /// `CPDF_Pattern(CPDF_Document* doc, RetainPtr<CPDF_Object> pObj,
    /// const CFX_Matrix& parentMatrix)`
    pub(crate) fn new(
        document: Weak<Document>,
        pattern_obj: Object,
        parent_matrix: &Matrix,
    ) -> Self {
        PatternBase {
            document,
            pattern_obj,
            pattern_to_form: Matrix::IDENTITY,
            parent_matrix: *parent_matrix,
        }
    }

    /// `CPDF_Pattern::pattern_to_form`: the /Matrix of the pattern and
    /// then the matrix of what it is used in.
    pub fn pattern_to_form(&self) -> &Matrix {
        &self.pattern_to_form
    }

    /// `CPDF_Pattern::document`: the document, while it is there.
    pub fn document(&self) -> Option<Rc<Document>> {
        self.document.upgrade()
    }

    /// `CPDF_Pattern::pattern_obj`: the dictionary or stream of the
    /// pattern; of a shading that is not a pattern, the shading.
    pub fn pattern_obj(&self) -> &Object {
        &self.pattern_obj
    }

    /// `CPDF_Pattern::parent_matrix`
    pub fn parent_matrix(&self) -> &Matrix {
        &self.parent_matrix
    }

    /// `CPDF_Pattern::SetPatternToFormMatrix`
    pub(crate) fn set_pattern_to_form_matrix(&mut self) {
        let matrix = match self.pattern_obj.get_dict() {
            Some(dict) => dict.get_matrix_for("Matrix"),
            None => Matrix::IDENTITY,
        };
        self.pattern_to_form = matrix * self.parent_matrix;
    }
}

/// `RetainPtr<CPDF_Pattern>`: a tiling pattern or a shading pattern.
#[derive(Debug, Clone)]
pub enum Pattern {
    Tiling(Rc<TilingPattern>),
    Shading(Rc<ShadingPattern>),
}

impl Pattern {
    /// `CPDF_Pattern::AsTilingPattern`
    pub fn as_tiling_pattern(&self) -> Option<&Rc<TilingPattern>> {
        match self {
            Pattern::Tiling(pattern) => Some(pattern),
            Pattern::Shading(_) => None,
        }
    }

    /// `CPDF_Pattern::AsShadingPattern`
    pub fn as_shading_pattern(&self) -> Option<&Rc<ShadingPattern>> {
        match self {
            Pattern::Tiling(_) => None,
            Pattern::Shading(pattern) => Some(pattern),
        }
    }

    /// The members of the base class.
    pub fn base(&self) -> &PatternBase {
        match self {
            Pattern::Tiling(pattern) => pattern.base(),
            Pattern::Shading(pattern) => pattern.base(),
        }
    }

    /// `CPDF_Pattern::pattern_to_form`
    pub fn pattern_to_form(&self) -> &Matrix {
        self.base().pattern_to_form()
    }

    /// Whether the two handles are of the same pattern: what comparing two
    /// `CPDF_Pattern` pointers is in PDFium.
    pub fn ptr_eq(&self, other: &Pattern) -> bool {
        match (self, other) {
            (Pattern::Tiling(a), Pattern::Tiling(b)) => Rc::ptr_eq(a, b),
            (Pattern::Shading(a), Pattern::Shading(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl From<Rc<TilingPattern>> for Pattern {
    fn from(pattern: Rc<TilingPattern>) -> Self {
        Pattern::Tiling(pattern)
    }
}

impl From<Rc<ShadingPattern>> for Pattern {
    fn from(pattern: Rc<ShadingPattern>) -> Self {
        Pattern::Shading(pattern)
    }
}
