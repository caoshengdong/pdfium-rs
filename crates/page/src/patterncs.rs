// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_patterncs.cpp, cpdf_patterncs.h

//! The Pattern colour space, with the base colour space that uncoloured
//! tiling patterns are painted in, if it has one.

use std::rc::Rc;

use parser::{Array, Document};

use crate::colorspace::{
    ColorSpace, Family, MAX_PATTERN_COLOR_COMPS, PatternValue, VisitedSet, has_same_array,
};
use crate::docpagedata::DocPageData;
use crate::fxge_standin::RgbStruct;

/// `CPDF_PatternCS`
#[derive(Debug)]
pub struct PatternCs {
    base_cs: Option<Rc<ColorSpace>>,
}

impl PatternCs {
    /// `CPDF_PatternCS()`
    pub(crate) fn new() -> Self {
        PatternCs { base_cs: None }
    }

    /// `CPDF_PatternCS::v_Load`: one component for the pattern and those of
    /// the base colour space; one when the base cannot be loaded.
    pub(crate) fn v_load(
        &mut self,
        doc: Option<&Document>,
        array: &Rc<Array>,
        visited: &mut VisitedSet,
    ) -> u32 {
        let base_cs = array.get_direct_object_at(1);
        if has_same_array(array, base_cs.as_ref()) {
            return 0;
        }

        let Some(page_data) = doc.and_then(DocPageData::from_document) else {
            return 0;
        };
        self.base_cs = page_data.get_color_space_guarded(base_cs.as_ref(), None, visited);
        let Some(base_cs) = &self.base_cs else {
            return 1;
        };

        if base_cs.get_family() == Family::Pattern {
            return 0;
        }

        if base_cs.component_count() > MAX_PATTERN_COLOR_COMPS as u32 {
            return 0;
        }

        base_cs.component_count() + 1
    }

    /// `CPDF_PatternCS::GetPatternRGB`: the colour of the components of
    /// `value` in the base colour space. `None` without one.
    pub fn get_pattern_rgb(&self, value: &PatternValue) -> Option<RgbStruct<f32>> {
        self.base_cs.as_ref()?.get_rgb(value.get_comps())
    }
}
