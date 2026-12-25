// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_allstates.cpp, cpdf_allstates.h

//! `CPDF_AllStates`: the whole graphics state of the content stream parser:
//! what the objects get, and the matrices and positions that only the parser
//! needs.

use std::ops::{Deref, DerefMut};

use fxcrt::{Matrix, PointF};
use fxge::graphstate::{LineCap, LineJoin};
use parser::utility::read_array_elements_to_vector;
use parser::{Array, Dictionary, Object};

use crate::graphicstates::GraphicStates;
use crate::streamcontentparser::StreamContentParser;
use crate::util::{clamp, id_bytes};

/// `CPDF_AllStates`. It dereferences to its [`GraphicStates`], where PDFium
/// has a getter for each of their parts.
#[derive(Debug, Clone)]
pub struct AllStates {
    graphic_states: GraphicStates,
    text_matrix: Matrix,
    ctm: Matrix,
    parent_matrix: Matrix,
    text_pos: PointF,
    text_line_pos: PointF,
    text_leading: f32,
    text_rise: f32,
    text_horz_scale: f32,
}

impl Default for AllStates {
    fn default() -> Self {
        AllStates {
            graphic_states: GraphicStates::new(),
            text_matrix: Matrix::IDENTITY,
            ctm: Matrix::IDENTITY,
            parent_matrix: Matrix::IDENTITY,
            text_pos: PointF::default(),
            text_line_pos: PointF::default(),
            text_leading: 0.0,
            text_rise: 0.0,
            text_horz_scale: 1.0,
        }
    }
}

impl Deref for AllStates {
    type Target = GraphicStates;
    fn deref(&self) -> &GraphicStates {
        &self.graphic_states
    }
}

impl DerefMut for AllStates {
    fn deref_mut(&mut self) -> &mut GraphicStates {
        &mut self.graphic_states
    }
}

/// `static_cast<CFX_GraphStateData::LineCap>(int)`. The enum has 8 bits, so
/// the value is cut to them; PDFium draws a cap it does not know as butt.
pub(crate) fn line_cap_from_int(value: i32) -> LineCap {
    match value as u8 {
        1 => LineCap::Round,
        2 => LineCap::Square,
        _ => LineCap::Butt,
    }
}

/// `static_cast<CFX_GraphStateData::LineJoin>(int)`. See
/// [`line_cap_from_int`].
pub(crate) fn line_join_from_int(value: i32) -> LineJoin {
    match value as u8 {
        1 => LineJoin::Round,
        2 => LineJoin::Bevel,
        _ => LineJoin::Miter,
    }
}

impl AllStates {
    /// `CPDF_AllStates()`
    pub fn new() -> Self {
        Self::default()
    }

    /// `CPDF_AllStates::SetLineDash`
    pub fn set_line_dash(&mut self, array: &Array, phase: f32) {
        let dashes = read_array_elements_to_vector(array, array.size());
        self.mutable_graph_state().set_line_dash(dashes, phase);
    }

    /// `CPDF_AllStates::GetTransformedTextPosition`
    pub fn get_transformed_text_position(&self) -> PointF {
        self.ctm.transform(self.text_matrix.transform(PointF::new(
            self.text_pos.x,
            self.text_pos.y + self.text_rise,
        )))
    }

    /// `CPDF_AllStates::ResetTextPosition`
    pub fn reset_text_position(&mut self) {
        self.text_line_pos = PointF::default();
        self.text_pos = PointF::default();
    }

    /// `CPDF_AllStates::MoveTextPoint`
    pub fn move_text_point(&mut self, point: PointF) {
        self.text_line_pos += point;
        self.text_pos = self.text_line_pos;
    }

    /// `CPDF_AllStates::MoveTextToNextLine`
    pub fn move_text_to_next_line(&mut self) {
        self.text_line_pos.y -= self.text_leading;
        self.text_pos = self.text_line_pos;
    }

    /// `CPDF_AllStates::IncrementTextPositionX`
    pub fn increment_text_position_x(&mut self, value: f32) {
        self.text_pos.x += value;
    }

    /// `CPDF_AllStates::IncrementTextPositionY`
    pub fn increment_text_position_y(&mut self, value: f32) {
        self.text_pos.y += value;
    }

    /// `CPDF_AllStates::text_matrix`
    pub fn text_matrix(&self) -> &Matrix {
        &self.text_matrix
    }

    /// `CPDF_AllStates::set_text_matrix`
    pub fn set_text_matrix(&mut self, matrix: &Matrix) {
        self.text_matrix = *matrix;
    }

    /// `CPDF_AllStates::current_transformation_matrix`
    pub fn current_transformation_matrix(&self) -> &Matrix {
        &self.ctm
    }

    /// `CPDF_AllStates::set_current_transformation_matrix`
    pub fn set_current_transformation_matrix(&mut self, matrix: &Matrix) {
        self.ctm = *matrix;
    }

    /// `CPDF_AllStates::prepend_to_current_transformation_matrix`
    pub fn prepend_to_current_transformation_matrix(&mut self, matrix: &Matrix) {
        self.ctm = *matrix * self.ctm;
    }

    /// `CPDF_AllStates::parent_matrix`: the matrix that the patterns of the
    /// content stream are placed with.
    pub fn parent_matrix(&self) -> &Matrix {
        &self.parent_matrix
    }

    /// `CPDF_AllStates::set_parent_matrix`
    pub fn set_parent_matrix(&mut self, matrix: &Matrix) {
        self.parent_matrix = *matrix;
    }

    /// `CPDF_AllStates::set_text_leading`
    pub fn set_text_leading(&mut self, value: f32) {
        self.text_leading = value;
    }

    /// `CPDF_AllStates::set_text_rise`
    pub fn set_text_rise(&mut self, value: f32) {
        self.text_rise = value;
    }

    /// `CPDF_AllStates::text_horz_scale`
    pub fn text_horz_scale(&self) -> f32 {
        self.text_horz_scale
    }

    /// `CPDF_AllStates::set_text_horz_scale`
    pub fn set_text_horz_scale(&mut self, value: f32) {
        self.text_horz_scale = value;
    }

    /// `CPDF_AllStates::graphic_states`
    pub fn graphic_states(&self) -> &GraphicStates {
        &self.graphic_states
    }
}

impl StreamContentParser<'_> {
    /// `CPDF_AllStates::ProcessExtGS`: sets the entries of a graphics state
    /// dictionary in the current state of the parser. An entry counts by
    /// the first four bytes of its key.
    ///
    /// PDFium has it in `CPDF_AllStates` with the parser as a parameter. It
    /// is only ever called on the current state of that parser.
    pub(crate) fn process_ext_gs(&mut self, gs: &Dictionary) {
        for (key, value) in gs.entries() {
            let Some(object) = value.get_direct() else {
                continue;
            };

            match id_bytes(&key) {
                b"LW" => self
                    .cur_states
                    .mutable_graph_state()
                    .set_line_width(object.get_number()),
                b"LC" => self
                    .cur_states
                    .mutable_graph_state()
                    .set_line_cap(line_cap_from_int(object.get_integer())),
                b"LJ" => self
                    .cur_states
                    .mutable_graph_state()
                    .set_line_join(line_join_from_int(object.get_integer())),
                b"ML" => self
                    .cur_states
                    .mutable_graph_state()
                    .set_miter_limit(object.get_number()),
                b"D" => {
                    let Some(dash) = object.as_array() else {
                        continue;
                    };
                    let Some(array) = dash.get_array_at(0) else {
                        continue;
                    };
                    self.cur_states.set_line_dash(&array, dash.get_float_at(1));
                }
                b"RI" => self
                    .cur_states
                    .mutable_general_state()
                    .set_render_intent(&object.get_string()),
                b"Font" => {
                    let Some(font) = object.as_array() else {
                        continue;
                    };
                    self.cur_states
                        .mutable_text_state()
                        .set_font_size(font.get_float_at(1));
                    let font = self.find_font(&font.get_byte_string_at(0));
                    self.cur_states.mutable_text_state().set_font(font);
                }
                b"TR" if gs.key_exist("TR2") => {}
                b"TR" | b"TR2" => {
                    let function = (!object.is_name()).then_some(object);
                    self.cur_states.mutable_general_state().set_tr(function);
                }
                b"BM" => {
                    let mode = match object.as_array() {
                        Some(array) => array.get_byte_string_at(0),
                        None => object.get_string(),
                    };
                    let general_state = self.cur_states.mutable_general_state();
                    general_state.set_blend_mode(&mode);
                    if general_state.get_blend_type() > fxge::dib::BlendMode::Multiply {
                        self.object_holder.set_background_alpha_needed(true);
                    }
                }
                b"SMas" => {
                    let mask_dict = object.as_dictionary().cloned();
                    let has_mask = mask_dict.is_some();
                    let ctm = *self.cur_states.current_transformation_matrix();
                    let general_state = self.cur_states.mutable_general_state();
                    general_state.set_soft_mask(mask_dict);
                    if has_mask {
                        general_state.set_smask_matrix(&ctm);
                    }
                }
                b"CA" => self
                    .cur_states
                    .mutable_general_state()
                    .set_stroke_alpha(clamp(object.get_number(), 0.0, 1.0)),
                b"ca" => self
                    .cur_states
                    .mutable_general_state()
                    .set_fill_alpha(clamp(object.get_number(), 0.0, 1.0)),
                b"OP" => {
                    let op = object.get_integer() != 0;
                    let general_state = self.cur_states.mutable_general_state();
                    general_state.set_stroke_op(op);
                    if !gs.key_exist("op") {
                        general_state.set_fill_op(op);
                    }
                }
                b"op" => self
                    .cur_states
                    .mutable_general_state()
                    .set_fill_op(object.get_integer() != 0),
                b"OPM" => self
                    .cur_states
                    .mutable_general_state()
                    .set_op_mode(object.get_integer()),
                b"BG" if gs.key_exist("BG2") => {}
                b"BG" | b"BG2" => self.set_general_object(object, |state, o| state.set_bg(o)),
                b"UCR" if gs.key_exist("UCR2") => {}
                b"UCR" | b"UCR2" => self.set_general_object(object, |state, o| state.set_ucr(o)),
                b"HT" => self.set_general_object(object, |state, o| state.set_ht(o)),
                b"FL" => self
                    .cur_states
                    .mutable_general_state()
                    .set_flatness(object.get_number()),
                b"SM" => self
                    .cur_states
                    .mutable_general_state()
                    .set_smoothness(object.get_number()),
                b"SA" => self
                    .cur_states
                    .mutable_general_state()
                    .set_stroke_adjust(object.get_integer() != 0),
                b"AIS" => self
                    .cur_states
                    .mutable_general_state()
                    .set_alpha_source(object.get_integer() != 0),
                b"TK" => self
                    .cur_states
                    .mutable_general_state()
                    .set_text_knockout(object.get_integer() != 0),
                _ => {}
            }
        }
    }

    fn set_general_object(
        &mut self,
        object: Object,
        set: impl FnOnce(&mut crate::generalstate::GeneralState, Option<Object>),
    ) {
        set(self.cur_states.mutable_general_state(), Some(object));
    }
}

#[cfg(test)]
mod tests {
    // PDFium has no unit test for this file. The graphics state
    // dictionaries are tested with the content stream parser.
    use super::*;

    #[test]
    fn text_positions() {
        let mut states = AllStates::new();
        states.set_text_matrix(&Matrix::new(2.0, 0.0, 0.0, 2.0, 10.0, 10.0));
        states.set_current_transformation_matrix(&Matrix::new(1.0, 0.0, 0.0, 1.0, 100.0, 0.0));
        states.move_text_point(PointF::new(5.0, 6.0));
        states.increment_text_position_x(1.0);
        states.set_text_rise(1.0);
        assert_eq!(
            states.get_transformed_text_position(),
            PointF::new(122.0, 24.0)
        );
        states.set_text_leading(3.0);
        states.move_text_to_next_line();
        // The line starts at x = 5 again.
        assert_eq!(
            states.get_transformed_text_position(),
            PointF::new(120.0, 18.0)
        );
        states.reset_text_position();
        assert_eq!(
            states.get_transformed_text_position(),
            PointF::new(110.0, 12.0)
        );
    }

    #[test]
    fn line_styles_from_int() {
        assert_eq!(line_cap_from_int(2), LineCap::Square);
        assert_eq!(line_cap_from_int(3), LineCap::Butt);
        assert_eq!(line_cap_from_int(257), LineCap::Round);
        assert_eq!(line_join_from_int(2), LineJoin::Bevel);
        assert_eq!(line_join_from_int(-1), LineJoin::Miter);
    }
}
