// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_tilingpattern.cpp,
// cpdf_tilingpattern.h

//! Tiling patterns: the parameters and the content of the tile.

use std::cell::Cell;
use std::rc::{Rc, Weak};

use fxcrt::{FloatRect, Matrix};
use parser::{Document, Object, Stream};

use crate::allstates::AllStates;
use crate::form::Form;
use crate::pageobject::PageObjectBase;
use crate::pattern::PatternBase;

/// `CPDF_TilingPattern`
#[derive(Debug)]
pub struct TilingPattern {
    base: PatternBase,
    colored: Cell<bool>,
    bbox: Cell<FloatRect>,
    xstep: Cell<f32>,
    ystep: Cell<f32>,
}

impl TilingPattern {
    /// `CPDF_TilingPattern(CPDF_Document* doc, RetainPtr<CPDF_Object>
    /// pPatternObj, const CFX_Matrix& parentMatrix)`. `pattern_obj` is a
    /// dictionary or a stream.
    pub(crate) fn new(
        document: Weak<Document>,
        pattern_obj: Object,
        parent_matrix: &Matrix,
    ) -> Self {
        let mut base = PatternBase::new(document, pattern_obj, parent_matrix);
        let colored = base
            .pattern_obj()
            .get_dict()
            .is_some_and(|dict| dict.get_integer_for("PaintType") == 1);
        base.set_pattern_to_form_matrix();
        TilingPattern {
            base,
            colored: Cell::new(colored),
            bbox: Cell::new(FloatRect::default()),
            xstep: Cell::new(0.0),
            ystep: Cell::new(0.0),
        }
    }

    /// The members of `CPDF_Pattern`.
    pub fn base(&self) -> &PatternBase {
        &self.base
    }

    /// `CPDF_TilingPattern::Load`: reads the parameters and parses the
    /// content of the tile, with the general state of the object that is
    /// painted with it. `None` for a pattern that is not a stream.
    ///
    /// As in PDFium this parses each time; whoever draws the pattern keeps
    /// the result.
    pub fn load(&self, page_object: &PageObjectBase) -> Option<Form> {
        let stream = self.load_parameters()?;
        let mut form = Form::new(&self.base.document()?, None, stream);

        let mut all_states = AllStates::new();
        all_states.mutable_color_state().emplace();
        all_states.mutable_graph_state().emplace();
        all_states.mutable_text_state().emplace();
        *all_states.mutable_general_state() = page_object.general_state().clone();
        form.parse_content_with(Some(&all_states), Some(self.base.parent_matrix()), None);
        Some(form)
    }

    /// The part of `CPDF_TilingPattern::Load` that does not parse the
    /// content: reads /PaintType, /XStep and /YStep, and for
    /// a pattern that is a stream also /BBox. Returns the stream that the
    /// form of the tile is to be parsed from, with
    /// [`parent_matrix`](PatternBase::parent_matrix) as its matrix; `None`
    /// for a pattern that is not a stream, for which `Load` returns no
    /// form.
    pub fn load_parameters(&self) -> Option<Rc<Stream>> {
        let dict = self.base.pattern_obj().get_dict()?;
        self.colored.set(dict.get_integer_for("PaintType") == 1);
        self.xstep.set(dict.get_float_for("XStep").abs());
        self.ystep.set(dict.get_float_for("YStep").abs());

        let stream = self.base.pattern_obj().as_stream()?;

        // PDFium parses the content of the form here, then reads the box.
        self.bbox.set(dict.get_rect_for("BBox"));
        Some(Rc::clone(stream))
    }

    /// `CPDF_TilingPattern::colored`: whether the tile has its own colours
    /// (/PaintType 1).
    pub fn colored(&self) -> bool {
        self.colored.get()
    }

    /// `CPDF_TilingPattern::bbox`. Empty until the pattern is loaded.
    pub fn bbox(&self) -> FloatRect {
        self.bbox.get()
    }

    /// `CPDF_TilingPattern::x_step`. 0 until the pattern is loaded.
    pub fn x_step(&self) -> f32 {
        self.xstep.get()
    }

    /// `CPDF_TilingPattern::y_step`. 0 until the pattern is loaded.
    pub fn y_step(&self) -> f32 {
        self.ystep.get()
    }
}
