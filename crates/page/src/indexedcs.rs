// Copyright 2022 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fpdfapi/page/cpdf_indexedcs.cpp, cpdf_indexedcs.h

//! The Indexed colour space: a table of colours of a base colour space.

use std::rc::Rc;

use parser::{Array, Document, Object, StreamAcc};

use crate::colorspace::{ColorSpace, Family, VisitedSet, has_same_array};
use crate::docpagedata::DocPageData;
use crate::fxge_standin::RgbStruct;

/// `IndexedColorMinMax`: the least value of a component of the base colour
/// space and, in `max`, the size of its range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IndexedColorMinMax {
    pub min: f32,
    pub max: f32,
}

/// `CPDF_IndexedCS`
#[derive(Debug)]
pub struct IndexedCs {
    base_cs: Option<Rc<ColorSpace>>,
    max_index: i32,
    lookup_table: Vec<u8>,
    component_min_max: Vec<IndexedColorMinMax>,
}

impl IndexedCs {
    /// `CPDF_IndexedCS()`
    pub(crate) fn new() -> Self {
        IndexedCs {
            base_cs: None,
            max_index: 0,
            lookup_table: Vec::new(),
            component_min_max: Vec::new(),
        }
    }

    /// `CPDF_IndexedCS::v_Load`
    pub(crate) fn v_load(
        &mut self,
        doc: Option<&Document>,
        array: &Rc<Array>,
        visited: &mut VisitedSet,
    ) -> u32 {
        if array.size() < 4 {
            return 0;
        }

        let base_obj = array.get_direct_object_at(1);
        if has_same_array(array, base_obj.as_ref()) {
            return 0;
        }

        let Some(page_data) = doc.and_then(DocPageData::from_document) else {
            return 0;
        };
        self.base_cs = page_data.get_color_space_guarded(base_obj.as_ref(), None, visited);
        let Some(base_cs) = &self.base_cs else {
            return 0;
        };

        // The base color space cannot be a Pattern or Indexed space,
        // according to ISO 32000-1:2008 section 8.6.6.3.
        let family = base_cs.get_family();
        if family == Family::Indexed || family == Family::Pattern {
            return 0;
        }

        let base_component_count = base_cs.component_count();
        debug_assert!(base_component_count != 0);
        self.component_min_max = (0..base_component_count)
            .map(|i| {
                let (_, min, max) = base_cs.get_default_value(i as i32);
                IndexedColorMinMax {
                    min,
                    max: max - min,
                }
            })
            .collect();

        // ISO 32000-1:2008 section 8.6.6.3 says the maximum value is 255.
        // Clamp the value to this range, so that images with an out-of-range
        // hival value can still be loaded.
        self.max_index = array.get_integer_at(2).clamp(0, 255);

        let Some(table_obj) = array.get_direct_object_at(3) else {
            return 0;
        };

        match &table_obj {
            Object::String(str_obj) => {
                self.lookup_table = str_obj.get_string().as_bytes().to_vec();
            }
            Object::Stream(stream_obj) => {
                let mut acc = StreamAcc::new(Rc::clone(stream_obj));
                acc.load_all_data_filtered();
                self.lookup_table = acc.get_span().to_vec();
            }
            _ => {}
        }
        1
    }

    /// `CPDF_IndexedCS::GetRGB`: the colour of the index in `buf`. `None`
    /// for an index that is negative, more than the greatest index, or
    /// beyond the table.
    pub(crate) fn get_rgb(&self, buf: &[f32]) -> Option<RgbStruct<f32>> {
        // `static_cast<int32_t>` of a float.
        let index = *buf.first()? as i32;
        if index < 0 || index > self.max_index {
            return None;
        }

        // `FX_SAFE_SIZE_T`
        let component_count = self.component_min_max.len();
        let length = (index as usize)
            .checked_add(1)?
            .checked_mul(component_count)?;
        if length > self.lookup_table.len() {
            return None;
        }

        let comps: Vec<f32> = self
            .component_min_max
            .iter()
            .enumerate()
            .map(|(i, comp)| {
                comp.min
                    + comp.max * f32::from(self.lookup_table[index as usize * component_count + i])
                        / 255.0
            })
            .collect();
        self.base_cs.as_ref()?.get_rgb(&comps)
    }

    /// `CPDF_IndexedCS::GetMaxIndex`: the greatest index, at most 255.
    pub fn get_max_index(&self) -> i32 {
        self.max_index
    }
}
